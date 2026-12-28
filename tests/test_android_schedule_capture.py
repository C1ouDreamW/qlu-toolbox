import base64
import http.server
import json
from pathlib import Path
import threading
import unittest

MOBILE = Path(__file__).resolve().parents[1] / 'apps/mobile'
CONTENT = bytes.fromhex('D0CF11E0A1B11AE1') + b'mock-timetable-body'
EXPORT = '/jwglxt/kbcx/xskbcx_cxDcExcelXskb.html'
FORM = f'<form method="post" action="{EXPORT}"><button type="submit">输出EXCEL</button></form>'
PAGES = {
    '/': FORM + '<script>setTimeout(()=>document.querySelector("form").submit(),600)</script>',
    '/native': FORM + '<script>setTimeout(()=>document.querySelector("button").click(),600)</script>',
    '/ajax': f'<script>setTimeout(()=>fetch("{EXPORT}",{{method:"POST",body:"xnm=2026"}}),600)</script>',
    '/iframe': '<iframe src="/native"></iframe>',
    '/xhr': f'<script>setTimeout(()=>{{const x=new XMLHttpRequest();x.open("POST","{EXPORT}");x.responseType="arraybuffer";x.send("xnm=2026");}},600)</script>',
    '/request-submit': FORM + '<script>setTimeout(()=>document.querySelector("form").requestSubmit(),600)</script>',
}


class MockSchoolHandler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = PAGES.get(self.path)
        if body is None:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header('Content-Type', 'text/html; charset=utf-8')
        self.end_headers()
        self.wfile.write(body.encode('utf-8'))

    def do_POST(self):
        if self.path != EXPORT:
            self.send_error(404)
            return
        self.rfile.read(int(self.headers.get('Content-Length', '0')))
        self.send_response(200)
        self.send_header('Content-Type', 'text/plain')
        self.end_headers()
        self.wfile.write(CONTENT)

    def log_message(self, *args):
        pass


class AndroidScheduleCaptureTests(unittest.TestCase):
    def test_android_packages_the_shared_dom_capture(self):
        native_sources = MOBILE / 'android/app/src/main/java/io/github/c1oudreamw/lumatile'
        activity = (native_sources / 'ScheduleImportActivity.kt').read_text(encoding='utf-8')
        plugin = (native_sources / 'SchedulePlugin.kt').read_text(encoding='utf-8')
        gradle = (MOBILE / 'android/app/build.gradle').read_text(encoding='utf-8')
        build_script = (MOBILE / 'scripts/build-webview-assets.mjs').read_text(encoding='utf-8')
        self.assertIn('assets.open("qlu-schedule-dom.js")', activity)
        self.assertIn('SOURCE_QLU_DOM', activity)
        self.assertIn('SOURCE_QLU_DOM', plugin)
        self.assertIn('buildWebViewAssets', gradle)
        self.assertIn('packages/school-web', gradle)
        self.assertIn('packages/school-web', build_script)
        self.assertIn('qlu-schedule-dom.js', build_script)

    def test_android_script_captures_native_ajax_and_frames(self):
        from playwright.sync_api import sync_playwright
        script = (MOBILE.parent.parent / 'packages/school-web/schedule-export-interceptor.js').read_text(encoding='utf-8')
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), MockSchoolHandler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f'http://127.0.0.1:{server.server_port}'
        with sync_playwright() as pw:
            try:
                browser = pw.chromium.launch(channel='msedge', headless=True)
            except Exception as error:
                self.skipTest(str(error))
            try:
                for path in ['/', '/native', '/ajax', '/iframe', '/xhr', '/request-submit']:
                    with self.subTest(path=path):
                        page = browser.new_page()
                        # 先安装拦截脚本，再推进模拟页面的 600ms 导出定时器，避免慢 CI 抢跑。
                        page.clock.install(time=0)
                        page.clock.pause_at(1000)
                        requests = []
                        page.on('request', lambda r: requests.append(r.url) if 'cxDcExcel' in r.url else None)
                        page.goto(base + path)
                        self.assertTrue(page.evaluate(script))
                        page.clock.run_for(600)
                        page.wait_for_function('window.__LUMATILE_SCHEDULE_IMPORT__.result', polling=50, timeout=5000)
                        state = page.evaluate('window.__LUMATILE_SCHEDULE_IMPORT__')
                        self.assertTrue(json.loads(state['result'])['ok'], state['result'])
                        self.assertEqual(base64.b64decode(state['base64']), CONTENT)
                        self.assertEqual(len(requests), 1)
                        page.close()
            finally:
                browser.close()
