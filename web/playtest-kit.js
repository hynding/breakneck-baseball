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
    const ev = new PointerEvent(ptype, {
      pointerId: id, pointerType: 'touch', isPrimary: true, clientX: x, clientY: y, bubbles: true, cancelable: true,
      pressure: type === 'touchend' ? 0 : 0.5, button: type === 'touchmove' ? -1 : 0, buttons: type === 'touchend' ? 0 : 1,
    });
    // winit reads a move through getCoalescedEvents(), which is empty on a
    // synthetic event: without this a drag never moves and every aim is zero.
    ev.getCoalescedEvents = () => [ev];
    // Under device emulation Chrome halves a synthetic event's offsetX/Y
    // (seen at DPR 2: client 384 -> offset 192), and winit reads the offset:
    // every tap landed at half its coordinates. Pin the offset to the canvas.
    const r = c.getBoundingClientRect();
    Object.defineProperty(ev, 'offsetX', { get: () => x - r.left });
    Object.defineProperty(ev, 'offsetY', { get: () => y - r.top });
    c.dispatchEvent(ev);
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

  // --- staying awake in a hidden pane -------------------------------------
  // A pane that is not on screen throttles requestAnimationFrame to a few
  // frames a second and may freeze the page between tool calls. PT.awake()
  // swaps rAF for a 16 ms timer and holds a Web Lock plus a near-silent
  // audio node so the page keeps running. Frame-pacing numbers taken while
  // it is on mean nothing; turn it on only to play, never to measure.
  PT.awake = () => {
    if (PT.isAwake) return 'already';
    PT.isAwake = true;
    let id = 0;
    const timers = new Map();
    window.requestAnimationFrame = (cb) => {
      const i = ++id;
      timers.set(i, setTimeout(() => { timers.delete(i); cb(performance.now()); }, 16));
      return i;
    };
    window.cancelAnimationFrame = (i) => { clearTimeout(timers.get(i)); timers.delete(i); };
    try { navigator.locks.request('pt-keepalive', () => new Promise(() => {})); } catch (e) { /* older browsers */ }
    try {
      const ac = new AudioContext(), osc = ac.createOscillator(), gain = ac.createGain();
      gain.gain.value = 0.0001;
      osc.connect(gain).connect(ac.destination);
      osc.start();
    } catch (e) { /* no audio, no matter */ }
    return 'awake';
  };
  if (new URLSearchParams(location.search).get('playtest') === 'awake') PT.awake();

  // --- a whole game, one side ---------------------------------------------
  // The scoreboard as the last bb-score line gave it.
  PT.score = () => {
    for (let i = PT.log.length - 1; i >= 0; i--) {
      const m = /bb-score ([TB])(\d+) away=(\d+) home=(\d+) b=(\d) s=(\d) o=(\d) on=(\S+)/.exec(PT.log[i].msg);
      if (m) return { half: m[1], inning: +m[2], away: +m[3], home: +m[4], b: +m[5], s: +m[6], o: +m[7], on: m[8] };
    }
    return { half: 'T', inning: 1, away: 0, home: 0, b: 0, s: 0, o: 0, on: '---' };
  };
  PT.over = () => PT.log.some((l) => /bb-state game-over/.test(l.msg));
  // The game pauses itself when the page loses focus (the person clicks
  // another window). True while the pause board is up.
  PT.paused = () => {
    for (let i = PT.log.length - 1; i >= 0; i--) {
      if (/bb-paused/.test(PT.log[i].msg)) return true;
      if (/bb-state/.test(PT.log[i].msg)) return false;
    }
    return false;
  };
  const ENDED = /bb-state (game-over|menu)/;
  // Plays the side that bats in half `me` ('B' = home, the 1P side; 'T' =
  // away, player two) until the game ends: pitches `aims` in turn on
  // defense and swings by `plan` on offense. `act` is that side's action
  // key. `opts.field(L)` may steer or throw after contact. Records each
  // pitch in PT.plays like the loops above.
  PT.playGame = (opts = {}) => {
    if (PT.busy) return 'busy';
    PT.busy = true;
    const aims = opts.aims || ['', 'KeyW', '', 'KeyS', '', 'KeyA', '', 'KeyD'];
    const plan = opts.plan || ((i) => ({ off: ((i % 5) - 2) * 25 }));
    const me = opts.me || 'B', act = opts.act || 'Space';
    (async () => {
      let n = 0;
      while (!PT.stopFlag && !PT.over()) {
        try {
          if (PT.paused()) { PT.pauses = (PT.pauses || 0) + 1; await PT.key('Escape'); await PT.sleep(1200); continue; }
          if (PT.score().half !== me) {
            const L = PT.log.length, t0 = now(), aim = aims[n % aims.length];
            await PT.seq(aim ? `${aim}+${act}` : act);
            const p = await PT.next(/bb-pitch/, 5000);
            if (p) {
              await PT.sleep(2200);
              if (PT.log.slice(L).some((l) => /bb-contact/.test(l.msg))) {
                if (opts.field) await opts.field(L);
                await settled(L);
              }
              record('pitch', t0, L, { aim });
              n++;
            }
            await PT.sleep(700);
          } else {
            const p = await PT.next(/bb-pitch|bb-state|bb-paused/, 8000);
            if (!p) continue;
            if (ENDED.test(p.msg)) break;
            if (!/bb-pitch/.test(p.msg)) continue;
            const L = PT.log.indexOf(p);
            const pressIn = Number(/press_in_ms=(-?\d+)/.exec(p.msg)?.[1] ?? 300);
            const swing = plan(n, p.msg);
            if (swing) {
              await PT.sleep(Math.max(0, pressIn + (swing.off || 0) - (swing.aim ? 60 : 0)));
              if (swing.aim) { PT.down(swing.aim); await PT.sleep(60); }
              await PT.key(act, 50);
              if (swing.aim) PT.up(swing.aim);
            }
            await PT.sleep(1500);
            if (PT.log.slice(L).some((l) => /bb-contact/.test(l.msg))) await settled(L);
            record('swing', p.t - 1200, L, { swing });
            n++;
          }
        } catch (e) {
          PT.log.push({ t: now(), level: 'onerror', msg: `playGame: ${e && e.stack || e}` });
          await PT.sleep(500);
        }
      }
      PT.busy = false;
    })();
    return 'started';
  };

  // --- rules audit over the event log -------------------------------------
  // Walks the bb-score lines and flags any step baseball does not allow:
  // counts that jump, outs that vanish, runners who appear from nowhere,
  // an inning that ends short of three outs. Returns the oddities.
  PT.audit = () => {
    const odd = [];
    const runners = (on) => on.replace(/-/g, '').length;
    let prev = null, calls = [];
    for (const l of PT.log) {
      const c = /bb-call (.*)/.exec(l.msg);
      if (c) { calls.push(c[1]); continue; }
      const m = /bb-score ([TB])(\d+) away=(\d+) home=(\d+) b=(\d) s=(\d) o=(\d) on=(\S+)/.exec(l.msg);
      if (/bb-state playing/.test(l.msg)) { prev = null; calls = []; continue; }
      if (!m) continue;
      const cur = { t: l.t, half: m[1], inn: +m[2], away: +m[3], home: +m[4], b: +m[5], s: +m[6], o: +m[7], on: m[8] };
      if (prev) {
        const flag = (why) => odd.push(`${l.t} ${why}: ${JSON.stringify(prev)} -> ${JSON.stringify(cur)} calls=${calls.join('/')}`);
        const sameHalf = prev.half === cur.half && prev.inn === cur.inn;
        if (cur.b > 3 || cur.s > 2 || cur.o > 2) flag('count out of range');
        if (cur.away < prev.away || cur.home < prev.home) flag('runs went down');
        if (sameHalf) {
          const batting = cur.half === 'T' ? 'away' : 'home', other = batting === 'away' ? 'home' : 'away';
          if (cur[other] !== prev[other]) flag('fielding team scored');
          if (cur.o < prev.o) flag('outs went down');
          if (cur.b - prev.b > 1 || cur.s - prev.s > 1) flag('count jumped');
          const dOut = cur.o - prev.o, dRun = cur[batting] - prev[batting];
          const gone = runners(prev.on) - runners(cur.on);
          // Everyone who left the bases scored or was put out, give or take the batter.
          const batter = gone + (0) - dOut - dRun;
          if (batter !== 0 && batter !== -1) flag('runners unaccounted for');
          if (dOut > 3) flag('more than three outs');
        } else {
          const next = prev.half === 'T' ? (cur.half === 'B' && cur.inn === prev.inn) : (cur.half === 'T' && cur.inn === prev.inn + 1);
          if (!next) flag('inning order');
          if (cur.o !== 0 || cur.b !== 0 || cur.s !== 0 || runners(cur.on) !== 0) flag('half did not start clean');
        }
      }
      prev = cur;
      calls = [];
    }
    return odd;
  };

  PT.status = () => ({ t: now(), fps: PT.fps, frames: PT.frames.length, log: PT.log.length, busy: !!PT.busy, recErr: PT.recErr, w: innerWidth, h: innerHeight, dpr: devicePixelRatio });
})();
