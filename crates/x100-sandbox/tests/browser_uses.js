const { chromium } = require('playwright');
const http = require('http');
const fs = require('fs');

const page = `<title>a</title><h1>Hi</h1><input id=i>
<button onclick="fetch('/echo',{method:'POST',body:i.value}).then(r=>r.text()).then(t=>o.textContent=t)">go</button>
<p id=o></p><a id=d href=/file download=file.txt>file</a>`;

function answer(asked, reply) {
  if (asked.url === '/echo') {
    let body = '';
    asked.on('data', (d) => (body += d));
    asked.on('end', () => reply.end('got ' + body));
    return;
  }
  if (asked.url === '/worker.js') {
    reply.setHeader('content-type', 'text/javascript');
    reply.end('onmessage = (e) => postMessage(e.data * 2)');
    return;
  }
  if (asked.url === '/file') {
    reply.setHeader('content-disposition', 'attachment');
    reply.end('downloaded');
    return;
  }
  reply.setHeader('content-type', 'text/html');
  reply.end(page);
}

async function serve(from) {
  for (let port = from; port < 32768; port++) {
    const server = http.createServer(answer);
    const open = await new Promise((done) => {
      server.once('error', () => done(false));
      server.listen(port, '127.0.0.1', () => done(true));
    });
    if (open) return port;
  }
  throw new Error('no port of this sandbox is free');
}

function check(ok, what) {
  if (!ok) throw new Error(what);
}

const uses = {
  async form(b, at) {
    const p = await b.newPage();
    await p.goto(at);
    await p.fill('#i', 'abc');
    await p.click('button');
    await p.waitForFunction(() => document.querySelector('#o').textContent === 'got abc');
    check((await p.screenshot()).length > 1000, 'an empty picture');
  },
  async pages(b, at) {
    const c = await b.newContext();
    const [p, q] = [await c.newPage(), await c.newPage()];
    await p.goto(at);
    await q.goto(at);
    await p.fill('#i', '1');
    await q.fill('#i', '2');
    check((await p.inputValue('#i')) === '1', 'pages are mixed up');
  },
  async contexts(b, at) {
    const [c, d] = [await b.newContext(), await b.newContext()];
    const [p, q] = [await c.newPage(), await d.newPage()];
    await p.goto(at);
    await q.goto(at);
    await p.evaluate(() => (localStorage.k = '1'));
    check(!(await q.evaluate(() => localStorage.k)), 'contexts share storage');
  },
  async context_after_context(b, at) {
    for (let i = 0; i < 5; i++) {
      const c = await b.newContext();
      await (await c.newPage()).goto(at);
      await c.close();
    }
  },
  async origins(b, at, other) {
    const p = await b.newPage();
    await p.goto(at);
    await p.goto(other);
    await p.goBack();
    await p.reload();
  },
  async frame(b, at, other) {
    const p = await b.newPage();
    await p.goto(at);
    await p.evaluate(
      (src) =>
        new Promise((done) => {
          const f = document.createElement('iframe');
          f.src = src;
          f.onload = done;
          document.body.append(f);
        }),
      other,
    );
    check((await p.frames()[1].locator('h1').innerText()) === 'Hi', 'an empty frame');
  },
  async popup(b, at, other) {
    const p = await b.newPage();
    await p.goto(at);
    const [q] = await Promise.all([
      p.waitForEvent('popup'),
      p.evaluate((to) => void window.open(to), other),
    ]);
    await q.waitForLoadState();
    await q.close();
    await p.title();
  },
  async worker(b, at) {
    const p = await b.newPage();
    await p.goto(at);
    const twice = await p.evaluate(
      () =>
        new Promise((done) => {
          const w = new Worker('/worker.js');
          w.onmessage = (e) => done(e.data);
          w.postMessage(21);
        }),
    );
    check(twice === 42, 'the worker said ' + twice);
  },
  async webgl(b, at) {
    const p = await b.newPage();
    await p.goto(at);
    const seen = await p.evaluate(() => {
      const g = document.createElement('canvas').getContext('webgl');
      if (!g) return 'no context';
      g.clearColor(1, 0, 0, 1);
      g.clear(g.COLOR_BUFFER_BIT);
      const pixel = new Uint8Array(4);
      g.readPixels(0, 0, 1, 1, g.RGBA, g.UNSIGNED_BYTE, pixel);
      return String(pixel);
    });
    check(seen === '255,0,0,255', 'WebGL drew ' + seen);
  },
  async phone(b, at) {
    const c = await b.newContext({
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 3,
      isMobile: true,
      hasTouch: true,
    });
    const p = await c.newPage();
    await p.goto(at);
    await p.tap('button');
    await p.screenshot({ fullPage: true });
  },
  async video(b, at) {
    const c = await b.newContext({ recordVideo: { dir: 'video' } });
    const p = await c.newPage();
    await p.goto(at);
    await p.waitForTimeout(700);
    await c.close();
    check(fs.statSync(await p.video().path()).size > 1000, 'an empty video');
  },
  async trace(b, at) {
    const c = await b.newContext();
    await c.tracing.start({ screenshots: true, snapshots: true });
    await (await c.newPage()).goto(at);
    await c.tracing.stop({ path: 'trace.zip' });
    check(fs.statSync('trace.zip').size > 1000, 'an empty trace');
  },
  async download(b, at) {
    const p = await b.newPage();
    await p.goto(at);
    const [file] = await Promise.all([p.waitForEvent('download'), p.click('#d')]);
    await file.saveAs('file.txt');
    check(fs.readFileSync('file.txt', 'utf8') === 'downloaded', 'another file');
  },
  async file(b) {
    fs.writeFileSync('page.html', '<title>from a file</title>');
    const p = await b.newPage();
    await p.goto('file://' + process.cwd() + '/page.html');
    check((await p.title()) === 'from a file', 'another page');
  },
};

(async () => {
  const first = await serve(20000);
  const [at, other] = [first, await serve(first + 1)].map((p) => `http://127.0.0.1:${p}/`);
  let failed = 0;
  for (const [name, use] of Object.entries(uses)) {
    let browser;
    try {
      browser = await chromium.launch();
      await use(browser, at, other);
      console.log('ok', name);
    } catch (e) {
      failed += 1;
      console.log('FAILED', name, String(e.message || e).slice(0, 600));
    } finally {
      if (browser) await browser.close();
    }
  }
  process.exit(failed ? 1 : 0);
})();
