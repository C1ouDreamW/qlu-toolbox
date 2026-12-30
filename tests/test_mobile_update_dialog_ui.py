"""Android 更新、公告和关于页的浏览器回归。先执行 Debug 移动端构建。"""
import functools
import http.server
import json
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[1]
VIEWPORT = {'width': 390, 'height': 780}

NOTES = '\n'.join([
    '这是以显示修复与兼容性调整为主的修复版本，用较长的更新说明验证弹窗高度不会失控。',
    '',
    '### 修复',
    '',
    '- 修复桌面端深色模式启动时的闪白问题（#8）。',
    '- 修复 `分项成绩导出` 所选学年学期暂无成绩时的误导性报错。',
    '- 修复课表导入时同一单元格多门课被整体丢弃的问题。',
    '- 修复学分统计在真实教务环境读取失败的问题。',
    '- 修复深色模式下多处配色问题。',
    '- 修复公告弹窗眉标显示为英文的问题。',
    '',
    '### 更改',
    '',
    '- 自动检查更新与匿名统计改为胶囊开关。',
    '- 详情见 [Release 页面](https://github.com/C1ouDreamW/lumatile/releases)。',
    '',
])

MANIFEST = {
    'schemaVersion': 1,
    'applicationId': 'io.github.c1oudreamw.lumatile',
    'versionCode': 101,
    'version': '9.0.1',
    'channel': 'stable',
    'platform': 'android',
    'tag': 'v9.0.1',
    'commit': 'c' * 40,
    'notes': NOTES,
    'publishedAt': '2026-09-18T00:00:00.000Z',
    'artifacts': {'apk': {
        'filename': 'LumaTile-Android-v9.0.1.apk',
        'directUrl': 'https://api.lumatile.cn/releases/v9.0.1/LumaTile-Android-v9.0.1.apk',
        'githubUrl': 'https://github.com/C1ouDreamW/qlu-toolbox/releases/download/v9.0.1/LumaTile-Android-v9.0.1.apk',
        'sha256': 'a' * 64,
        'size': 6408718,
        'hosted': True,
    }},
}

BUILD = {
    'version': '9.0.0',
    'channel': 'stable',
    'applicationId': 'io.github.c1oudreamw.lumatile',
    'productName': 'LumaTile',
    'updatesEnabled': True,
    'telemetryEnabled': False,
    'commit': None,
}

STUB = {
    'localStorage': {
        'scheduleStartPage': 'toolbox',
        'legalNoticeAcceptedVersion': '2026-07-19',
        'autoUpdateCheck': 'true',
        'anonymousStats': 'false',
    },
    'headers': [
        {'name': 'App', 'methods': [{'name': 'addListener', 'rtype': 'callback'}]},
        {'name': 'AppUpdate', 'methods': [
            {'name': 'getCurrentVersion', 'rtype': 'promise'},
            {'name': 'canInstallPackages', 'rtype': 'promise'},
            {'name': 'openInstallPermissionSettings', 'rtype': 'promise'},
            {'name': 'downloadAndInstall', 'rtype': 'promise'},
            {'name': 'addListener', 'rtype': 'callback'},
        ]},
        {'name': 'GradeExport', 'methods': [
            {'name': 'getActiveTask', 'rtype': 'promise'},
            {'name': 'listTasks', 'rtype': 'promise'},
            {'name': 'addListener', 'rtype': 'callback'},
            {'name': 'removeAllListeners', 'rtype': 'promise'},
        ]},
    ],
    'native': {
        'AppUpdate': {'getCurrentVersion': {
            'applicationId': BUILD['applicationId'], 'versionCode': 100, 'versionName': BUILD['version'], 'channel': BUILD['channel'],
        }, 'canInstallPackages': {'allowed': True}},
        'GradeExport': {'getActiveTask': {'task': None}, 'listTasks': {'tasks': []}},
    },
}

INIT_SCRIPT = ''';const s=window.__stub;
for (const [key, value] of Object.entries(s.localStorage)) localStorage.setItem(key, value);
window.__requests = [];
window.__downloads = [];
window.CapacitorCustomPlatform={name:'android'};
window.Capacitor={PluginHeaders:s.headers,
  nativePromise:(plugin,method,options)=>{
    if(plugin==='AppUpdate' && method==='downloadAndInstall'){
      window.__downloads.push(options.apkUrl);
      return Promise.reject({code:'UPDATE_HTTP_ERROR',message:'unavailable'});
    }
    return Promise.resolve(((s.native[plugin]||{})[method])??{});},
  nativeCallback:()=>1};
window.fetch=async(url)=>{
  const target=String(url);window.__requests.push(target);
  const body=s.routes[target];
  return body===undefined ? new Response('',{status:404}) :
    new Response(JSON.stringify(body),{status:200,headers:{'Content-Type':'application/json'}});
};'''


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass


class MobileUpdateDialogTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        metadata = ROOT / 'apps/mobile/build-info.json'
        package = ROOT / 'apps/mobile/package.json'
        if not metadata.exists() or json.loads(metadata.read_text())['version'] != json.loads(package.read_text())['version']:
            raise unittest.SkipTest('Build the mobile renderer before running UI regression tests')

        # 使用实际 Vite 配置，测试元数据只注入到临时渲染器。
        dist = cls.enterClassContext(tempfile.TemporaryDirectory(prefix='lumatile-mobile-ui-'))
        subprocess.run(['node', '--input-type=module', '-e', '''
import { build } from 'vite'
await build({
  root: 'apps/mobile',
  define: { __LUMATILE_BUILD__: process.argv[2] },
  build: { outDir: process.argv[1] },
  logLevel: 'error',
})
''', dist, json.dumps(BUILD)], cwd=ROOT, check=True)

        from playwright.sync_api import sync_playwright
        pw = cls.enterClassContext(sync_playwright())
        try:
            cls.browser = pw.chromium.launch(channel='msedge', headless=True)
        except Exception as error:
            raise unittest.SkipTest(f'Edge unavailable: {error}') from error
        cls.addClassCleanup(cls.browser.close)
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(QuietHandler, directory=dist))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        cls.addClassCleanup(thread.join)
        cls.addClassCleanup(server.server_close)
        cls.addClassCleanup(server.shutdown)
        cls.url = f'http://127.0.0.1:{server.server_port}'
        cls.public = 'https://api.lumatile.cn/public'
        cls.channel = f'{cls.public}/channels/stable'

    def open_page(self, routes, auto_update=True):
        page = self.browser.new_page(viewport=VIEWPORT)
        self.addCleanup(page.close)
        local = {**STUB['localStorage'], 'autoUpdateCheck': str(auto_update).lower()}
        page.add_init_script('window.__stub=' + json.dumps({**STUB, 'routes': routes, 'localStorage': local}) + INIT_SCRIPT)
        page.goto(self.url)
        return page

    def test_update_notes_render_markdown_without_filling_the_screen(self):
        page = self.open_page({f'{self.channel}/releases/android.json': MANIFEST})
        notes = page.locator('.update-notes')
        notes.locator('.md-heading').first.wait_for()
        self.assertEqual(notes.locator('.md-heading').count(), 2)
        self.assertEqual(notes.locator('li').count(), 8)
        self.assertEqual(notes.locator('code').first.inner_text(), '分项成绩导出')
        text = notes.inner_text()
        self.assertNotIn('###', text)
        self.assertNotIn('- 修复', text)
        self.assertIn('Release 页面', text)
        self.assertEqual(notes.locator('a').count(), 0)
        self.assertLessEqual(notes.bounding_box()['height'], 190)
        dialog_box = page.locator('.update-dialog').bounding_box()
        self.assertLessEqual(dialog_box['height'], VIEWPORT['height'] * 0.72)
        self.assertGreaterEqual(dialog_box['y'], VIEWPORT['height'] * 0.2)
        page.set_viewport_size({'width': 360, 'height': 480})
        notes.wait_for()
        self.assertLessEqual(notes.bounding_box()['height'], 130)
        self.assertLessEqual(page.locator('.update-dialog').bounding_box()['height'], 408)

    def test_download_checks_policy_only_after_click_and_offers_website_after_failure(self):
        endpoint = f'{self.public}/distribution.json'
        page = self.open_page({
            f'{self.channel}/releases/android.json': MANIFEST,
            endpoint: {'schemaVersion': 1, 'updatedAt': MANIFEST['publishedAt'], 'groups': {
                'android': {'mode': 'website', 'websiteUrl': 'https://lumatile.cn'},
                'desktop': {'mode': 'server', 'websiteUrl': 'https://lumatile.cn'},
            }},
        })
        install = page.get_by_role('button', name='下载并安装')
        install.wait_for()
        self.assertNotIn(endpoint, page.evaluate('window.__requests'))
        install.click()
        link = page.get_by_role('dialog').get_by_role('link', name='前往官网下载')
        link.wait_for()
        self.assertEqual(link.get_attribute('href'), 'https://lumatile.cn')
        self.assertIn(endpoint, page.evaluate('window.__requests'))
        self.assertEqual(page.evaluate('window.__downloads'), [MANIFEST['artifacts']['apk']['githubUrl']])

    def test_manual_update_failure_shows_website_card(self):
        page = self.open_page({}, auto_update=False)
        page.get_by_role('button', name='我的', exact=True).click()
        page.get_by_role('button', name='检查更新').click()
        link = page.get_by_role('link', name='前往官网下载')
        link.wait_for()
        self.assertEqual(link.get_attribute('href'), 'https://lumatile.cn')
        self.assertIn('无法检查更新，请检查网络连接', page.get_by_role('button', name='检查更新').inner_text())

    def test_announcement_link_and_about_links_preserve_built_in_entries(self):
        config_url = f'{self.channel}/config.json'
        config = {'schemaVersion': 1, 'channel': 'stable', 'revision': 1, 'publishedAt': MANIFEST['publishedAt'],
                  'modules': {'links': {'schemaVersion': 1, 'data': {'helpDoc': 'https://example.org/help'}}}}
        for valid in [True, False]:
            with self.subTest(valid=valid):
                config['modules']['links']['data']['qqGroup'] = 'https://qm.qq.com/q/example' if valid else 'https://qm.qq.com.example.org'
                page = self.open_page({
                    config_url: config,
                    f'{self.channel}/announcement.json': {'schemaVersion': 1, 'active': True, 'announcement': {
                        'id': 'notice', 'title': '更新公告', 'body': '合成公告', 'level': 'info', 'url': 'https://lumatile.cn',
                    }},
                }, auto_update=False)
                link = page.get_by_role('link', name='查看详情')
                link.wait_for()
                self.assertEqual(link.get_attribute('href'), 'https://lumatile.cn')
                page.get_by_role('button', name='知道了').click()
                page.get_by_role('button', name='我的', exact=True).click()
                page.get_by_role('button', name='关于与声明').click()
                for entry in ['GitHub', '复制 QQ 群号', '联系作者', '反馈与建议']:
                    self.assertTrue(page.get_by_text(entry, exact=True).is_visible())
                if valid:
                    self.assertEqual(page.get_by_role('link', name='帮助文档').get_attribute('href'), 'https://example.org/help')
                else:
                    self.assertEqual(page.get_by_role('link', name='QQ 群直达').count(), 0)


if __name__ == '__main__':
    unittest.main()
