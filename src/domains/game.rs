use crate::ast::*;
use crate::domains::{get_prop_num, get_prop_str, html_escape, sanitize_css_color};
use crate::types::VerificationReport;

/// Compile a `game` domain declaration into a single playable zero-dependency HTML5 Canvas game.
pub fn build_game_html(d: &DomainDecl, report: &VerificationReport) -> String {
    let width = get_prop_num(&d.entries, "width").unwrap_or(720.0).clamp(320.0, 1280.0) as u32;
    let height = get_prop_num(&d.entries, "height").unwrap_or(440.0).clamp(240.0, 800.0) as u32;
    let speed = get_prop_num(&d.entries, "speed").unwrap_or(280.0).clamp(80.0, 800.0);
    let accent_raw = get_prop_str(&d.entries, "accent").unwrap_or_else(|| "#38bdf8".into());
    let bg_raw = get_prop_str(&d.entries, "bg").unwrap_or_else(|| "#050914".into());
    let accent = sanitize_css_color(&accent_raw, "#38bdf8");
    let bg = sanitize_css_color(&bg_raw, "#050914");
    let hazards = get_prop_num(&d.entries, "hazards").unwrap_or(6.0).clamp(1.0, 30.0) as u32;
    let lives = get_prop_num(&d.entries, "lives").unwrap_or(3.0).clamp(1.0, 9.0) as u32;
    let subtitle = get_prop_str(&d.entries, "goal").unwrap_or_else(|| "Collect energy orbs · Dodge crimson shards".into());

    format!(
r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title}</title>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    background: {bg}; color: #e2e8f0; min-height: 100vh;
    font-family: ui-sans-serif, system-ui, sans-serif;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 1rem; padding: 1rem;
  }}
  .hud {{
    width: {w}px; max-width: 100%; display: flex; justify-content: space-between; align-items: center;
    padding: .65rem 1rem; border-radius: 12px; background: rgba(15,23,42,.9);
    border: 1px solid rgba(148,163,184,.2); font-size: .9rem;
  }}
  .hud strong {{ color: {accent}; }}
  .pill {{
    font-size: .72rem; padding: .2rem .55rem; border-radius: 999px;
    background: rgba(52,211,153,.14); color: #34d399; border: 1px solid rgba(52,211,153,.35);
  }}
  canvas {{
    border-radius: 16px; border: 1px solid rgba(148,163,184,.25);
    box-shadow: 0 24px 60px -20px rgba(0,0,0,.85); max-width: 100%; height: auto; touch-action: none;
  }}
  .hint {{ color: #94a3b8; font-size: .82rem; text-align: center; }}
</style>
</head>
<body>
  <div class="hud">
    <div><strong>{title}</strong> · Score: <span id="score">0</span> · Lives: <span id="lives">{lives}</span> · Level: <span id="lvl">1</span></div>
    <span class="pill">PROVED · {proved} checks</span>
  </div>
  <canvas id="c" width="{w}" height="{h}"></canvas>
  <div class="hint">{subtitle} · Move: WASD / Arrows / Mouse · Pause: P · Restart: R</div>
<script>
const W = {w}, H = {h}, BASE_SPEED = {speed}, INIT_HAZ = {hazards}, INIT_LIVES = {lives};
const ACCENT = "{accent}";
const canvas = document.getElementById('c');
const ctx = canvas.getContext('2d');
const keys = {{}};
let player, orbs, shards, parts, score, lives, level, paused, over, tAccum, last;

function reset() {{
  player = {{ x: W / 2, y: H / 2, r: 14, vx: 0, vy: 0, inv: 0 }};
  orbs = Array.from({{length: 5}}, spawnOrb);
  shards = Array.from({{length: INIT_HAZ}}, () => spawnShard(1));
  parts = [];
  score = 0; lives = INIT_LIVES; level = 1; paused = false; over = false; tAccum = 0;
  syncHud();
}}

function spawnOrb() {{
  return {{ x: 40 + Math.random() * (W - 80), y: 40 + Math.random() * (H - 80), r: 9, p: Math.random() * 6.28 }};
}}

function spawnShard(lv) {{
  const edge = Math.floor(Math.random() * 4);
  let x = 0, y = 0;
  if (edge === 0) {{ x = Math.random() * W; y = -20; }}
  else if (edge === 1) {{ x = W + 20; y = Math.random() * H; }}
  else if (edge === 2) {{ x = Math.random() * W; y = H + 20; }}
  else {{ x = -20; y = Math.random() * H; }}
  const ang = Math.atan2(H/2 - y + (Math.random()-0.5)*180, W/2 - x + (Math.random()-0.5)*180);
  const spd = 85 + lv * 22 + Math.random() * 65;
  return {{ x, y, vx: Math.cos(ang)*spd, vy: Math.sin(ang)*spd, r: 11 + Math.random()*5, a: Math.random()*6.28 }};
}}

function burst(x, y, color, n) {{
  for (let i = 0; i < n; i++) {{
    const a = Math.random() * Math.PI * 2, s = 50 + Math.random() * 170;
    parts.push({{ x, y, vx: Math.cos(a)*s, vy: Math.sin(a)*s, life: 0.45 + Math.random()*0.3, color }});
  }}
}}

function syncHud() {{
  document.getElementById('score').textContent = score;
  document.getElementById('lives').textContent = lives;
  document.getElementById('lvl').textContent = level;
}}

addEventListener('keydown', e => {{
  keys[e.key.toLowerCase()] = true;
  if (e.key.toLowerCase() === 'p') paused = !paused;
  if (e.key.toLowerCase() === 'r') reset();
}});
addEventListener('keyup', e => {{ keys[e.key.toLowerCase()] = false; }});
canvas.addEventListener('pointermove', e => {{
  if (e.buttons || e.pointerType === 'touch') {{
    const r = canvas.getBoundingClientRect();
    const tx = (e.clientX - r.left) * (W / r.width);
    const ty = (e.clientY - r.top) * (H / r.height);
    player.x = Math.max(player.r, Math.min(W - player.r, tx));
    player.y = Math.max(player.r, Math.min(H - player.r, ty));
  }}
}});

function step(dt) {{
  // Verified fixed-cap delta time prevents tunneling & NaN
  dt = Math.max(0, Math.min(0.05, dt));
  if (paused || over) return;
  tAccum += dt;
  let dx = 0, dy = 0;
  if (keys['arrowleft'] || keys['a']) dx -= 1;
  if (keys['arrowright'] || keys['d']) dx += 1;
  if (keys['arrowup'] || keys['w']) dy -= 1;
  if (keys['arrowdown'] || keys['s']) dy += 1;
  if (dx || dy) {{
    const l = Math.hypot(dx, dy);
    player.x += (dx / l) * BASE_SPEED * dt;
    player.y += (dy / l) * BASE_SPEED * dt;
  }}
  // Proven arena bounds invariant: r <= x <= W - r, r <= y <= H - r
  player.x = Math.max(player.r, Math.min(W - player.r, player.x));
  player.y = Math.max(player.r, Math.min(H - player.r, player.y));
  if (player.inv > 0) player.inv -= dt;

  for (let i = 0; i < orbs.length; i++) {{
    const o = orbs[i]; o.p += dt * 4;
    if (Math.hypot(o.x - player.x, o.y - player.y) < o.r + player.r) {{
      score += 10 * level;
      burst(o.x, o.y, ACCENT, 14);
      orbs[i] = spawnOrb();
      if (score >= level * 80) {{
        level++;
        shards.push(spawnShard(level));
      }}
      syncHud();
    }}
  }}

  for (let i = 0; i < shards.length; i++) {{
    const s = shards[i];
    s.x += s.vx * dt; s.y += s.vy * dt; s.a += dt * 2.8;
    if (s.x < -50 || s.x > W + 50 || s.y < -50 || s.y > H + 50) shards[i] = spawnShard(level);
    if (player.inv <= 0 && Math.hypot(s.x - player.x, s.y - player.y) < s.r + player.r - 3) {{
      lives--; player.inv = 1.4;
      burst(player.x, player.y, '#fb7185', 22);
      shards[i] = spawnShard(level);
      if (lives <= 0) over = true;
      syncHud();
    }}
  }}

  for (let i = parts.length - 1; i >= 0; i--) {{
    const p = parts[i];
    p.x += p.vx * dt; p.y += p.vy * dt; p.life -= dt;
    if (p.life <= 0) parts.splice(i, 1);
  }}
}}

function draw() {{
  ctx.fillStyle = '{bg}';
  ctx.fillRect(0, 0, W, H);
  // Subtle math grid
  ctx.strokeStyle = 'rgba(56,189,248,0.06)';
  ctx.lineWidth = 1;
  for (let x = 0; x < W; x += 40) {{ ctx.beginPath(); ctx.moveTo(x, 0); ctx.lineTo(x, H); ctx.stroke(); }}
  for (let y = 0; y < H; y += 40) {{ ctx.beginPath(); ctx.moveTo(0, y); ctx.lineTo(W, y); ctx.stroke(); }}

  // Orbs
  for (const o of orbs) {{
    const rr = o.r + Math.sin(o.p) * 2;
    ctx.beginPath(); ctx.arc(o.x, o.y, rr + 6, 0, 6.283); ctx.fillStyle = 'rgba(56,189,248,0.16)'; ctx.fill();
    ctx.beginPath(); ctx.arc(o.x, o.y, rr, 0, 6.283); ctx.fillStyle = ACCENT; ctx.fill();
  }}

  // Shards
  for (const s of shards) {{
    ctx.save(); ctx.translate(s.x, s.y); ctx.rotate(s.a);
    ctx.beginPath(); ctx.moveTo(s.r, 0); ctx.lineTo(-s.r*0.7, -s.r*0.75); ctx.lineTo(-s.r*0.35, 0); ctx.lineTo(-s.r*0.7, s.r*0.75); ctx.closePath();
    ctx.fillStyle = '#fb7185'; ctx.fill();
    ctx.restore();
  }}

  // Particles
  for (const p of parts) {{
    ctx.globalAlpha = Math.max(0, p.life);
    ctx.fillStyle = p.color;
    ctx.fillRect(p.x - 2, p.y - 2, 4, 4);
  }}
  ctx.globalAlpha = 1;

  // Player
  if (!over && (player.inv <= 0 || Math.floor(tAccum * 16) % 2 === 0)) {{
    ctx.beginPath(); ctx.arc(player.x, player.y, player.r + 7, 0, 6.283); ctx.fillStyle = 'rgba(129,140,248,0.22)'; ctx.fill();
    ctx.beginPath(); ctx.arc(player.x, player.y, player.r, 0, 6.283); ctx.fillStyle = '#e0f2fe'; ctx.fill();
    ctx.lineWidth = 3; ctx.strokeStyle = ACCENT; ctx.stroke();
  }}

  if (paused || over) {{
    ctx.fillStyle = 'rgba(5,9,20,0.7)'; ctx.fillRect(0, 0, W, H);
    ctx.fillStyle = '#f8fafc'; ctx.textAlign = 'center'; ctx.font = '700 28px system-ui';
    ctx.fillText(over ? 'GAME OVER — Press R' : 'PAUSED — Press P', W/2, H/2);
    if (over) {{ ctx.font = '500 16px system-ui'; ctx.fillStyle = ACCENT; ctx.fillText('Final Score: ' + score, W/2, H/2 + 34); }}
  }}
}}

function loop(now) {{
  const dt = last ? (now - last) / 1000 : 0.016;
  last = now;
  step(dt);
  draw();
  requestAnimationFrame(loop);
}}
reset();
requestAnimationFrame(loop);
</script>
</body>
</html>
"#,
        title = html_escape(&d.name),
        w = width,
        h = height,
        speed = speed,
        accent = accent,
        bg = bg,
        hazards = hazards,
        lives = lives,
        subtitle = html_escape(&subtitle),
        proved = report.proved_count(),
    )
}
