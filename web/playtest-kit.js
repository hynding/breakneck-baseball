// Play-test kit. Loaded only when the page URL carries `?playtest` (or
// pasted into the console on a page that predates it). It drives the game
// through the *real* input path (keyboard and touch events on the canvas),
// keeps the game's console breadcrumbs (`bb-…` lines) as an event log, and
// records the canvas into a ring buffer so any play can be reviewed
// afterwards as a contact sheet.
//
// Everything hangs off `window.PT`. The play-test procedure that uses it is
// .claude/skills/playtester/SKILL.md.
(() => {
  if (window.PT) return;
  const cv = () => document.querySelector('canvas');
  const PT = (window.PT = { log: [], frames: [], t0: performance.now(), recMs: 100, keep: 900, waiters: [] });
  const now = () => Math.round(performance.now() - PT.t0);
  PT.now = now;
  PT.sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  // --- event log: the game's breadcrumbs, warnings and errors --------------
  for (const level of ['log', 'info', 'warn', 'error']) {
    const orig = console[level].bind(console);
    console[level] = (...a) => {
      const msg = a.map(String).join(' ');
      if (level === 'error' || level === 'warn' || /bb-|COACH|panic/.test(msg)) {
        const line = { t: now(), level, msg: msg.slice(0, 600) };
        PT.log.push(line);
        if (PT.log.length > 5000) PT.log.shift();
        PT.waiters = PT.waiters.filter((w) => !(w.re.test(msg) && (w.resolve(line), true)));
      }
      orig(...a);
    };
  }
  addEventListener('error', (e) => PT.log.push({ t: now(), level: 'onerror', msg: String(e.message) }));
  // Lines from index `i` on, compact: "<ms> <level> <text>".
  PT.lines = (i = 0, re = /./) => PT.log.slice(i).filter((l) => re.test(l.msg)).map((l) => `${l.t} ${l.level[0]} ${l.msg}`);
  // Resolves with the next log line matching `re`, or null after `ms`.
  PT.next = (re, ms = 15000) =>
    new Promise((resolve) => {
      const w = { re, resolve };
      PT.waiters.push(w);
      setTimeout(() => { PT.waiters = PT.waiters.filter((x) => x !== w); resolve(null); }, ms);
    });

  // --- keyboard ------------------------------------------------------------
  const KEYS = { Space: ' ', Enter: 'Enter', Escape: 'Escape' };
  const kev = (type, code) =>
    new KeyboardEvent(type, {
      code,
      key: KEYS[code] ?? (code.startsWith('Key') ? code[3].toLowerCase() : code.startsWith('Digit') ? code[5] : code),
      bubbles: true,
      cancelable: true,
    });
  PT.down = (code) => cv().dispatchEvent(kev('keydown', code));
  PT.up = (code) => cv().dispatchEvent(kev('keyup', code));
  PT.key = async (code, hold = 70) => {
    PT.down(code);
    await PT.sleep(hold);
    PT.up(code);
  };
  // PT.seq('KeyF', 500, 'KeyW+Space'): keys in order; "A+B" presses B while
  // A is held; numbers are waits in ms.
  PT.seq = async (...steps) => {
    for (const s of steps) {
      if (typeof s === 'number') await PT.sleep(s);
      else if (s.includes('+')) {
        const ks = s.split('+');
        ks.slice(0, -1).forEach(PT.down);
        await PT.sleep(60);
        await PT.key(ks.at(-1));
        ks.slice(0, -1).forEach(PT.up);
      } else await PT.key(s);
      await PT.sleep(40);
    }
  };

  // --- touch: real TouchEvents where the browser has them, else pointers ---
  let tid = 10;
  const fire = (type, id, x, y) => {
    const c = cv();
    if (typeof Touch === 'function' && typeof TouchEvent === 'function') {
      const t = new Touch({ identifier: id, target: c, clientX: x, clientY: y, pageX: x, pageY: y, radiusX: 8, radiusY: 8, force: 0.5 });
      const live = type === 'touchend' ? [] : [t];
      c.dispatchEvent(new TouchEvent(type, { touches: live, targetTouches: live, changedTouches: [t], bubbles: true, cancelable: true }));
    }
    const ptype = { touchstart: 'pointerdown', touchmove: 'pointermove', touchend: 'pointerup' }[type];
    c.dispatchEvent(new PointerEvent(ptype, {
      pointerId: id, pointerType: 'touch', isPrimary: true, clientX: x, clientY: y, bubbles: true, cancelable: true,
      pressure: type === 'touchend' ? 0 : 0.5, button: 0, buttons: type === 'touchend' ? 0 : 1,
    }));
  };
  PT.tap = async (x, y, hold = 60) => {
    const id = ++tid;
    fire('touchstart', id, x, y);
    await PT.sleep(hold);
    fire('touchend', id, x, y);
  };
  PT.swipe = async (x0, y0, x1, y1, ms = 120, holdEnd = 0) => {
    const id = ++tid;
    fire('touchstart', id, x0, y0);
    for (let i = 1; i <= 6; i++) {
      await PT.sleep(ms / 6);
      fire('touchmove', id, x0 + ((x1 - x0) * i) / 6, y0 + ((y1 - y0) * i) / 6);
    }
    if (holdEnd) await PT.sleep(holdEnd);
    fire('touchend', id, x1, y1);
  };

  // --- recorder: canvas -> video -> small bitmaps, ring-buffered -----------
  const oc = document.createElement('canvas');
  const og = oc.getContext('2d');
  let video = null, frameCount = 0, fpsT = performance.now();
  PT.fps = 0;
  const raf = (t) => {
    frameCount++;
    if (t - fpsT > 1000) { PT.fps = Math.round((frameCount * 1000) / (t - fpsT)); frameCount = 0; fpsT = t; }
    requestAnimationFrame(raf);
  };
  requestAnimationFrame(raf);
  const grab = async () => {
    try {
      const c = cv();
      if (c && !video) {
        video = document.createElement('video');
        video.muted = true;
        video.srcObject = c.captureStream(20);
        video.play();
      }
      if (video && video.videoWidth && PT.recMs) {
        const w = 480, h = Math.round((480 * video.videoHeight) / video.videoWidth);
        if (oc.width !== w || oc.height !== h) { oc.width = w; oc.height = h; }
        og.drawImage(video, 0, 0, w, h);
        const bmp = await createImageBitmap(oc);
        PT.frames.push({ t: now(), bmp });
        while (PT.frames.length > PT.keep) PT.frames.shift().bmp.close();
      }
    } catch (e) { PT.recErr = String(e); }
    setTimeout(grab, PT.recMs || 250);
  };
  grab();

  // Contact sheet of the frames between `from` and `to` (kit ms; zero or
  // negative = relative to now): at most `n` tiles in `cols` columns, drawn
  // over the page. Screenshot the page to read it; PT.hide() removes it.
  PT.sheet = (from = -6000, to = 0, n = 16, cols = 4) => {
    const t = now();
    if (from <= 0) from += t;
    if (to <= 0) to += t;
    const fr = PT.frames.filter((f) => f.t >= from && f.t <= to);
    const pick = fr.length <= n ? fr : Array.from({ length: n }, (_, i) => fr[Math.round((i * (fr.length - 1)) / (n - 1))]);
    let o = document.getElementById('pt-sheet');
    if (!o) {
      o = document.createElement('canvas');
      o.id = 'pt-sheet';
      o.style.cssText = 'position:fixed;left:0;top:0;z-index:99999;width:100vw;height:100vh;object-fit:contain;background:#000;pointer-events:none';
      document.body.appendChild(o);
    }
    if (!pick.length) return 'no frames';
    const tw = pick[0].bmp.width, th = pick[0].bmp.height, rows = Math.ceil(pick.length / cols);
    o.width = tw * cols;
    o.height = th * rows;
    const g = o.getContext('2d');
    g.fillStyle = '#000';
    g.fillRect(0, 0, o.width, o.height);
    g.font = 'bold 18px monospace';
    pick.forEach((f, i) => {
      const x = (i % cols) * tw, y = Math.floor(i / cols) * th;
      g.drawImage(f.bmp, x, y);
      g.fillStyle = '#000'; g.fillRect(x, y, 78, 22);
      g.fillStyle = '#ff0'; g.fillText(String(f.t), x + 4, y + 17);
    });
    o.style.display = 'block';
    return `${pick.length} tiles ${pick[0].t}..${pick.at(-1).t}`;
  };
  PT.hide = () => { const o = document.getElementById('pt-sheet'); if (o) o.style.display = 'none'; };

  // --- playing: background loops (a tool call may not outlive ~45 s) -------
  // Each finished pitch or plate appearance lands in PT.plays as
  // { i, kind, t0, t1, lines }; PT.show(i) draws its contact sheet.
  PT.plays = [];
  PT.stop = async () => { PT.stopFlag = true; while (PT.busy) await PT.sleep(200); PT.stopFlag = false; };
  const record = (kind, t0, L, extra = {}) => {
    const rec = { i: PT.plays.length, kind, t0, t1: now(), lines: PT.lines(L), ...extra };
    PT.plays.push(rec);
    return rec;
  };
  const settled = async (L) => {
    // After contact, wait for the play to finish: the next walk-up, duel or state line.
    const end = performance.now() + 20000;
    while (performance.now() < end) {
      if (PT.log.slice(L).some((l) => /bb-walkup|bb-state/.test(l.msg))) break;
      await PT.sleep(250);
    }
    await PT.sleep(700);
  };
  // Pitch with the given aim keys in turn ('' = no aim). `act` is the action
  // key (Space for P1, ControlRight for P2). Stops at `max`, on a state
  // change, or when the half-inning flips (a bb-score line changing half).
  PT.pitchLoop = (aims = ['KeyW', '', 'KeyS', 'KeyA', 'KeyD'], max = 30, act = 'Space') => {
    if (PT.busy) return 'busy';
    PT.busy = true;
    (async () => {
      for (let i = 0; i < max && !PT.stopFlag; i++) {
        const L = PT.log.length, t0 = now(), aim = aims[i % aims.length];
        await PT.seq(aim ? `${aim}+${act}` : act);
        const pitched = await PT.next(/bb-pitch/, 6000);
        if (pitched) {
          await PT.sleep(2200);
          if (PT.log.slice(L).some((l) => /bb-contact/.test(l.msg))) await settled(L);
        }
        const rec = record('pitch', t0, L, { aim });
        if (rec.lines.some((x) => /bb-state/.test(x))) break;
        await PT.sleep(900);
      }
      PT.busy = false;
    })();
    return 'started';
  };
  // Bat: for every pitch, `plan(n, pitchLine)` returns null (take) or
  // { off, aim } where `off` is ms early (-) or late (+) of dead-on and
  // `aim` an optional aim key held through the swing.
  PT.batLoop = (plan = () => ({ off: 0 }), max = 30, act = 'Space') => {
    if (PT.busy) return 'busy';
    PT.busy = true;
    (async () => {
      for (let i = 0; i < max && !PT.stopFlag; i++) {
        const p = await PT.next(/bb-pitch|bb-state/, 12000);
        if (!p) continue;
        if (/bb-state/.test(p.msg)) break;
        const L = PT.log.indexOf(p), t0 = p.t - 1200;
        const pressIn = Number(/press_in_ms=(-?\d+)/.exec(p.msg)?.[1] ?? 300);
        const swing = plan(i, p.msg);
        if (swing) {
          await PT.sleep(Math.max(0, pressIn + (swing.off || 0) - (swing.aim ? 60 : 0)));
          if (swing.aim) { PT.down(swing.aim); await PT.sleep(60); }
          await PT.key(act, 50);
          if (swing.aim) PT.up(swing.aim);
        }
        await PT.sleep(1500);
        if (PT.log.slice(L).some((l) => /bb-contact/.test(l.msg))) await settled(L);
        record('swing', t0, L, { swing });
      }
      PT.busy = false;
    })();
    return 'started';
  };
  PT.show = (i = -1, n = 16, cols = 4) => {
    const p = PT.plays.at(i);
    return p ? `${PT.sheet(p.t0, p.t1, n, cols)} ${JSON.stringify(p.lines)}` : 'no such play';
  };
  PT.summary = (from = 0) => ({
    busy: !!PT.busy,
    fps: PT.fps,
    plays: PT.plays.slice(from).map((p) => `${p.i}:${p.kind} ${p.lines.map((l) => l.replace(/^\d+ . (bb-)?/, '')).join(' | ')}`),
  });
  PT.status = () => ({ t: now(), fps: PT.fps, frames: PT.frames.length, log: PT.log.length, busy: !!PT.busy, recErr: PT.recErr, w: innerWidth, h: innerHeight, dpr: devicePixelRatio });
})();
