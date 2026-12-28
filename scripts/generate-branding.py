"""从 assets/logo.svg 和 assets/logo-alpha.svg 生成各端的品牌素材。"""

from io import BytesIO
import json
from pathlib import Path
import xml.etree.ElementTree as ET

from PIL import Image
from playwright.sync_api import sync_playwright


ROOT = Path(__file__).resolve().parents[1]
BRANDING = ROOT / "packages/branding"
DESKTOP = ROOT / "apps/desktop"
ANDROID_SRC = ROOT / "apps/mobile/android/app/src"
SVG_NS = "http://www.w3.org/2000/svg"
ET.register_namespace("", SVG_NS)


def render(page, svg, width, height=None):
    height = width if height is None else height
    page.set_viewport_size({"width": width, "height": height})
    page.set_content(f"<style>body{{margin:0}}svg{{display:block;width:100vw;height:100vh}}</style>{svg}")
    return Image.open(BytesIO(page.screenshot(omit_background=True))).convert("RGBA")


def centered(canvas, logo):
    canvas.alpha_composite(logo, ((canvas.width - logo.width) // 2, (canvas.height - logo.height) // 2))
    return canvas


def generate_desktop(page, logo_svg, *, alpha=False):
    suffix = "-alpha" if alpha else ""
    sizes = (16, 24, 32, 48, 64, 128, 256)
    windows_icons = [render(page, logo_svg, size) for size in sizes]
    windows_icons[-1].save(
        DESKTOP / f"assets/lumatile{suffix}.ico",
        sizes=[(size, size) for size in sizes],
        append_images=windows_icons[:-1],
    )
    mac_icons = [render(page, logo_svg, size) for size in (32, 64, 128, 256, 512, 1024)]
    mac_icons[-1].save(DESKTOP / f"assets/lumatile{suffix}.icns", append_images=mac_icons[:-1])

    installer = DESKTOP / "installer-assets"
    gradient = ("#49216b", "#772bc7") if alpha else ("#254fac", "#427cdb")
    # NSIS 的 Header / Sidebar 使用固定尺寸的 24 位 BMP。
    badge = render(page, logo_svg, 34)
    banner = installer_art(page, (150, 57), (104, 8, 41), badge, gradient)
    banner.convert("RGB").save(installer / f"installerHeader{suffix}.bmp")

    badge = render(page, logo_svg, 328)
    sidebar = installer_art(page, (907, 1734), (250, 982, 407), badge, gradient)
    if not alpha:
        sidebar.convert("RGB").save(installer / "installer-sidebar-source.png")
        sidebar.resize((328, 628), Image.Resampling.LANCZOS).save(installer / "installerSidebar-preview.png")
    sidebar.resize((164, 314), Image.Resampling.LANCZOS).convert("RGB").save(
        installer / f"installerSidebar{suffix}.bmp"
    )


def installer_art(page, size, badge_box, logo, gradient):
    width, height = size
    x, y, side = badge_box
    svg = f"""<svg xmlns="{SVG_NS}" width="{width}" height="{height}">
      <defs>
        <linearGradient id="blue" x1="0%" x2="100%" y1="0%" y2="100%">
          <stop offset="0%" stop-color="{gradient[0]}"/>
          <stop offset="100%" stop-color="{gradient[1]}"/>
        </linearGradient>
      </defs>
      <rect width="{width}" height="{height}" fill="url(#blue)"/>
      <rect x="{x}" y="{y}" width="{side}" height="{side}" rx="{side * .22}" fill="#fff"/>
    </svg>"""
    canvas = render(page, svg, width, height)
    inset = (side - logo.width) // 2
    canvas.alpha_composite(logo, (x + inset, y + inset))
    return canvas


def generate_android(page, logo_svg, *, alpha=False):
    resources = ANDROID_SRC / ("alpha" if alpha else "main") / "res"
    sizes = {
        "mdpi": (48, 108, (480, 320), 52),
        "hdpi": (72, 162, (800, 480), 78),
        "xhdpi": (96, 216, (1280, 720), 117),
        "xxhdpi": (144, 324, (1600, 960), 156),
        "xxxhdpi": (192, 432, (1920, 1280), 208),
    }
    # 保留各密度的画布和现有前景留白。圆形与普通图标共用字形，遮罩由系统应用。
    for density, (launcher, foreground, landscape, splash) in sizes.items():
        mipmap = resources / f"mipmap-{density}"
        mipmap.mkdir(parents=True, exist_ok=True)
        icon = centered(
            Image.new("RGBA", (launcher, launcher)),
            render(page, logo_svg, launcher * 11 // 12),
        )
        icon.save(mipmap / "ic_launcher.png")
        icon.save(mipmap / "ic_launcher_round.png")
        centered(
            Image.new("RGBA", (foreground, foreground)),
            render(page, logo_svg, foreground * 2 // 3),
        ).save(mipmap / "ic_launcher_foreground.png")
        # 启动主题引用启动器及其前景。只有主资源目录保留旧布局的备用启动图。
        if alpha:
            continue
        logo = render(page, logo_svg, splash)
        for direction, dimensions in (("land", landscape), ("port", landscape[::-1])):
            canvas = centered(Image.new("RGBA", dimensions, "white"), logo)
            canvas.save(resources / f"drawable-{direction}-{density}/splash.png")
            if density == "mdpi" and direction == "land":
                canvas.save(resources / "drawable/splash.png")


def generate_animation_geometry(page):
    selectors = {
        "topLeft": "#upper-left-tile",
        "topRight": "#upper-right-tile",
        "bottomLeft": "#lower-left-tile",
        "bottomRight": "#lower-right-tile",
        "lineTop": "#connecting-bars > :nth-child(1)",
        "lineMiddle": "#connecting-bars > :nth-child(2)",
        "lineBottom": "#connecting-bars > :nth-child(3)",
        "bottomBar": "#base-bar",
    }
    shapes = page.evaluate("""(selectors) => Object.entries(selectors).map(([name, selector]) => {
        const node = document.querySelector(selector);
        const { x, y, width, height } = node.getBBox();
        const color = node.getAttribute("fill") ?? node.parentElement.getAttribute("fill");
        const geometry = node.tagName === "rect"
            ? {radius: Number(node.getAttribute("rx"))}
            : {path: node.getAttribute("d")};
        return [name, {bounds: [x, y, width, height], ...geometry, color}];
    })""", selectors)
    geometry = "// 由 scripts/generate-branding.py 根据 assets/logo.svg 生成。\nexport const shapes = {\n"
    for name, shape in shapes:
        geometry += f"  {name}: {{\n"
        for key, value in shape.items():
            geometry += f"    {key}: {json.dumps(value)},\n"
        geometry += "  },\n"
    geometry += "} as const;\nexport type ShapeName = keyof typeof shapes;\n"
    (ROOT / "tools/logo-animation/src/logoGeometry.ts").write_text(geometry, encoding="utf-8", newline="\n")


def transparent_svg(svg):
    root = ET.fromstring(svg)
    background = root.find(f"{{{SVG_NS}}}rect[@id='background']")
    if background is not None:
        root.remove(background)
    ET.indent(root, space="  ")
    return ET.tostring(root, encoding="unicode") + "\n"


def main():
    original_svg = (ROOT / "assets/logo.svg").read_text(encoding="utf-8")
    logo_svg = transparent_svg(original_svg)
    alpha_svg = transparent_svg((ROOT / "assets/logo-alpha.svg").read_text(encoding="utf-8"))
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch()
        page = browser.new_page()
        render(page, logo_svg, 512).save(BRANDING / "lumatile.png")
        generate_animation_geometry(page)
        render(page, original_svg, 512).convert("RGB").save(BRANDING / "lumatile-white.png")
        generate_desktop(page, logo_svg)
        generate_android(page, logo_svg)
        render(page, alpha_svg, 512).save(BRANDING / "lumatile-alpha.png")
        generate_desktop(page, alpha_svg, alpha=True)
        generate_android(page, alpha_svg, alpha=True)
        browser.close()

    (BRANDING / "lumatile-alpha.svg").write_text(alpha_svg, encoding="utf-8", newline="\n")
    for destination in (
        BRANDING / "lumatile.svg",
        ROOT / "frontend/website/public/assets/logo.svg",
        ROOT / "frontend/console/public/logo.svg",
    ):
        destination.write_text(logo_svg, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
