use crate::ast::*;
use crate::domains::{get_arg_num, get_prop_num, get_prop_str, html_escape};
use crate::types::VerificationReport;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub fn new(x: f64, y: f64, z: f64) -> Self { Self { x, y, z } }
    fn len(self) -> f64 { (self.x * self.x + self.y * self.y + self.z * self.z).sqrt() }
    fn sub(self, o: Vec3) -> Vec3 { Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z) }
    fn add(self, o: Vec3) -> Vec3 { Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z) }
    fn scale(self, s: f64) -> Vec3 { Vec3::new(self.x * s, self.y * s, self.z * s) }
    fn dot(self, o: Vec3) -> f64 { self.x * o.x + self.y * o.y + self.z * o.z }
    fn norm(self) -> Vec3 {
        let l = self.len();
        if l < 1e-12 { Vec3::new(0.0, 1.0, 0.0) } else { self.scale(1.0 / l) }
    }
    fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        Vec3::new(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t, self.z + (o.z - self.z) * t)
    }
}

/// Sculta-compatible topological & manufacturing inspection report.
#[derive(Debug, Clone)]
pub struct MeshReport {
    pub units: String,
    pub verts: usize,
    pub tris: usize,
    pub edges: usize,
    pub boundary_edges: usize,
    pub non_manifold_edges: usize,
    pub flipped_edges: usize,
    pub consistent_winding: bool,
    pub watertight: bool,
    pub euler: i64,
    pub genus: i64,
    pub bbox_min: Vec3,
    pub bbox_max: Vec3,
    pub size_x: f64,
    pub size_y: f64,
    pub size_z: f64,
    pub volume: f64,
    pub area: f64,
    pub overhang_pct: f64,
    pub bed_x: f64,
    pub bed_y: f64,
    pub bed_fit: bool,
    pub pla_grams_est: f64,
    pub warnings: Vec<String>,
}

impl MeshReport {
    pub fn summary_line(&self) -> String {
        let mut s = format!(
            "WT={} NM={} B={} FLIP={} χ={} g={} | V={} E={} F={} | {:.2}×{:.2}×{:.2} {} | vol={:.1} {}³ | overhang={:.1}% | bed={}({}×{}) | PLA≈{:.1}g",
            if self.watertight { "ok" } else { "FAIL" },
            self.non_manifold_edges,
            self.boundary_edges,
            self.flipped_edges,
            self.euler,
            self.genus,
            self.verts,
            self.edges,
            self.tris,
            self.size_x,
            self.size_z,
            self.size_y,
            self.units,
            self.volume.abs(),
            self.units,
            self.overhang_pct,
            if self.bed_fit { "FIT" } else { if self.tris == 0 { "EMPTY" } else { "OVERFLOW" } },
            self.bed_x as u32,
            self.bed_y as u32,
            self.pla_grams_est,
        );
        if !self.warnings.is_empty() {
            s.push_str(&format!(" | WARN: {}", self.warnings.join("; ")));
        }
        s
    }
}

pub struct MeshData {
    pub name: String,
    pub vertices: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub accent: String,
    pub units: String,
    pub bed_x: f64,
    pub bed_y: f64,
    pub strict: bool,
    pub warnings: Vec<String>,
}

impl MeshData {
    pub fn inspect(&self) -> MeshReport {
        let mut edge_counts: HashMap<(u32, u32), usize> = HashMap::with_capacity(self.triangles.len() * 2);
        let mut directed_edges: HashMap<(u32, u32), usize> = HashMap::with_capacity(self.triangles.len() * 3);
        let mut bmin = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut bmax = Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);

        for v in &self.vertices {
            bmin.x = bmin.x.min(v.x); bmin.y = bmin.y.min(v.y); bmin.z = bmin.z.min(v.z);
            bmax.x = bmax.x.max(v.x); bmax.y = bmax.y.max(v.y); bmax.z = bmax.z.max(v.z);
        }
        if self.vertices.is_empty() {
            bmin = Vec3::new(0.0, 0.0, 0.0);
            bmax = Vec3::new(0.0, 0.0, 0.0);
        }

        let mut signed_vol = 0.0;
        let mut total_area = 0.0;
        let mut overhang_area = 0.0;
        let min_y_floor = bmin.y + 0.35;

        for t in &self.triangles {
            for (u, w) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let key = if u < w { (u, w) } else { (w, u) };
                *edge_counts.entry(key).or_insert(0) += 1;
                *directed_edges.entry((u, w)).or_insert(0) += 1;
            }
            let a = self.vertices[t[0] as usize];
            let b = self.vertices[t[1] as usize];
            let c = self.vertices[t[2] as usize];
            signed_vol += a.dot(b.cross(c)) / 6.0;
            let fnrm = b.sub(a).cross(c.sub(a));
            let twice_a = fnrm.len();
            let area = 0.5 * twice_a;
            total_area += area;
            // Downward overhang exceeding 45 deg off the build plate (ignoring bottom face resting on plate)
            if twice_a > 1e-12 && (a.y + b.y + c.y) / 3.0 > min_y_floor {
                let ny = fnrm.y / twice_a;
                if ny < -0.7071 {
                    overhang_area += area;
                }
            }
        }

        let edges = edge_counts.len();
        let boundary_edges = edge_counts.values().filter(|&&c| c == 1).count();
        let non_manifold_edges = edge_counts.values().filter(|&&c| c > 2).count();
        // Two adjacent triangles sharing an undirected edge must traverse it in opposite directions
        let flipped_edges = directed_edges.values().filter(|&&c| c > 1).count();
        let consistent_winding = !self.triangles.is_empty() && flipped_edges == 0;
        let watertight = !self.triangles.is_empty()
            && boundary_edges == 0
            && non_manifold_edges == 0
            && consistent_winding;
        let euler = self.vertices.len() as i64 - edges as i64 + self.triangles.len() as i64;
        let genus = if watertight { ((2 - euler) / 2).max(0) } else { 0 };

        let sx = (bmax.x - bmin.x).max(0.0);
        let sy = (bmax.y - bmin.y).max(0.0);
        let sz = (bmax.z - bmin.z).max(0.0);
        let bed_fit = !self.triangles.is_empty() && sx <= self.bed_x && sz <= self.bed_y;

        let mut warnings = self.warnings.clone();
        if self.triangles.is_empty() {
            warnings.push("mesh is empty (0 triangles)".to_string());
        }
        if !self.triangles.is_empty() && !consistent_winding {
            warnings.push(format!("inconsistent triangle winding ({} flipped half-edges)", flipped_edges));
        }

        // Convert volume to cm^3 if units == "mm"
        let vol_cm3 = if self.units == "mm" { signed_vol.abs() / 1000.0 } else { signed_vol.abs() };
        let pla_grams_est = vol_cm3 * 1.24 * 0.35; // effective estimate w/ walls + ~20% infill

        MeshReport {
            units: self.units.clone(),
            verts: self.vertices.len(),
            tris: self.triangles.len(),
            edges,
            boundary_edges,
            non_manifold_edges,
            flipped_edges,
            consistent_winding,
            watertight,
            euler,
            genus,
            bbox_min: bmin,
            bbox_max: bmax,
            size_x: sx,
            size_y: sy,
            size_z: sz,
            volume: signed_vol,
            area: total_area,
            overhang_pct: if total_area > 1e-9 { 100.0 * overhang_area / total_area } else { 0.0 },
            bed_x: self.bed_x,
            bed_y: self.bed_y,
            bed_fit,
            pla_grams_est,
            warnings,
        }
    }

    pub fn to_obj(&self) -> String {
        let mut s = format!("# Generated by Aleph × Sculta-Pipe CAD Kernel (units: {})\no {}\n", self.units, self.name);
        for v in &self.vertices {
            s.push_str(&format!("v {:.5} {:.5} {:.5}\n", v.x, v.y, v.z));
        }
        for n in &self.normals {
            s.push_str(&format!("vn {:.5} {:.5} {:.5}\n", n.x, n.y, n.z));
        }
        for t in &self.triangles {
            let a = t[0] + 1;
            let b = t[1] + 1;
            let c = t[2] + 1;
            s.push_str(&format!("f {}//{} {}//{} {}//{}\n", a, a, b, b, c, c));
        }
        s
    }

    pub fn to_stl_binary(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(84 + self.triangles.len() * 50);
        let mut header = [0u8; 80];
        let tag = format!("Aleph Sculta-Pipe ({}): {}", self.units, self.name);
        let tb = tag.as_bytes();
        header[..tb.len().min(80)].copy_from_slice(&tb[..tb.len().min(80)]);
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&(self.triangles.len() as u32).to_le_bytes());

        for t in &self.triangles {
            let v0 = self.vertices[t[0] as usize];
            let v1 = self.vertices[t[1] as usize];
            let v2 = self.vertices[t[2] as usize];
            let n = v1.sub(v0).cross(v2.sub(v0)).norm();
            for vec in [n, v0, v1, v2] {
                bytes.extend_from_slice(&(vec.x as f32).to_le_bytes());
                bytes.extend_from_slice(&(vec.y as f32).to_le_bytes());
                bytes.extend_from_slice(&(vec.z as f32).to_le_bytes());
            }
            bytes.extend_from_slice(&0u16.to_le_bytes());
        }
        bytes
    }

    /// Sculta-inspired interactive 3D Printing & CAD Studio HTML.
    pub fn to_viewer_html(&self, report: &VerificationReport, mr: &MeshReport) -> String {
        let mut v_arr = String::from("[");
        for (i, v) in self.vertices.iter().enumerate() {
            if i > 0 { v_arr.push(','); }
            v_arr.push_str(&format!("{:.3},{:.3},{:.3}", v.x, v.y, v.z));
        }
        v_arr.push(']');

        let mut t_arr = String::from("[");
        for (i, t) in self.triangles.iter().enumerate() {
            if i > 0 { t_arr.push(','); }
            t_arr.push_str(&format!("{},{},{}", t[0], t[1], t[2]));
        }
        t_arr.push(']');

        let wt_badge = if mr.watertight { "WT=ok" } else { "WT=FAIL" };
        let wt_color = if mr.watertight { "#34d399" } else { "#fb7185" };
        let fit_badge = if mr.bed_fit { "BED FIT" } else { "OVERFLOW" };
        let max_dim = mr.size_x.max(mr.size_y).max(mr.size_z).max(1.0);
        let init_zoom = 230.0 / max_dim;
        let bed_vis = (self.bed_x.min(self.bed_y) * 0.5).max(max_dim * 0.8);

        format!(
r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title} · Aleph × Sculta Studio</title>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    background: radial-gradient(circle at 50% 28%, #172554 0%, #050812 68%);
    color: #e2e8f0; min-height: 100vh; font-family: ui-sans-serif, system-ui, sans-serif;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: .75rem; padding: 1rem;
  }}
  .bar {{
    width: 820px; max-width: 100%; display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: .5rem;
    padding: .65rem 1rem; border-radius: 12px; background: rgba(15,23,42,.92); border: 1px solid rgba(148,163,184,.2); font-size: .84rem;
  }}
  .bar strong {{ color: {accent}; }}
  .pill {{ font-size: .72rem; padding: .2rem .55rem; border-radius: 999px; font-weight: 700; border: 1px solid currentColor; }}
  .controls {{ display: flex; gap: .4rem; flex-wrap: wrap; align-items: center; }}
  button {{
    background: rgba(56,189,248,.14); color: #e0f2fe; border: 1px solid rgba(56,189,248,.38);
    padding: .34rem .68rem; border-radius: 8px; cursor: pointer; font-size: .76rem; font-weight: 600;
  }}
  button.active {{ background: {accent}; color: #05111f; }}
  button.dl {{ background: rgba(52,211,153,.15); color: #6ee7b7; border-color: rgba(52,211,153,.4); }}
  canvas {{ border-radius: 16px; border: 1px solid rgba(148,163,184,.22); cursor: grab; max-width: 100%; background: rgba(4,8,18,.55); }}
  canvas:active {{ cursor: grabbing; }}
  .metrics {{
    width: 820px; max-width: 100%; display: grid; grid-template-columns: repeat(auto-fit, minmax(120px, 1fr)); gap: .5rem;
  }}
  .m {{ background: rgba(15,23,42,.82); border: 1px solid rgba(148,163,184,.16); border-radius: 10px; padding: .48rem .7rem; }}
  .m span {{ display: block; font-size: .68rem; color: #94a3b8; text-transform: uppercase; letter-spacing: .05em; }}
  .m strong {{ font-size: .88rem; color: #f8fafc; font-variant-numeric: tabular-nums; }}
</style>
</head>
<body>
  <div class="bar">
    <div style="display:flex;gap:.5rem;align-items:center;flex-wrap:wrap">
      <strong>{title}</strong>
      <span class="pill" style="color:{wt_color}">{wt_badge} · NM={nm} B={be}</span>
      <span class="pill" style="color:{accent}">{fit_badge}</span>
      <span style="color:#94a3b8;font-size:.76rem">PROVED ({proved})</span>
    </div>
    <div class="controls">
      <button id="bSpin" class="active" onclick="toggle('spin',this)">Turntable</button>
      <button id="bBed" class="active" onclick="toggle('bed',this)">Print Bed</button>
      <button id="bWire" onclick="setMode('wire')">Wire</button>
      <button id="bOver" onclick="setMode('overhang')">Overhang</button>
      <button id="bNorm" onclick="setMode('norm')">Normals</button>
      <button id="bSolid" class="active" onclick="setMode('solid')">Solid</button>
      <button class="dl" onclick="dlSTL()">↓ STL</button>
      <button class="dl" onclick="dlOBJ()">↓ OBJ</button>
    </div>
  </div>
  <canvas id="c" width="820" height="480"></canvas>
  <div class="metrics">
    <div class="m"><span>Size ({units})</span><strong>{sx:.1} × {sz:.1} × {sy:.1}</strong></div>
    <div class="m"><span>Topology</span><strong>χ={euler} · g={genus}</strong></div>
    <div class="m"><span>Vertices / Tris</span><strong>{verts} / {tris}</strong></div>
    <div class="m"><span>Volume ({units}³)</span><strong>{vol:.1}</strong></div>
    <div class="m"><span>Overhang &gt;45°</span><strong>{over:.1}%</strong></div>
    <div class="m"><span>PLA Mass Est.</span><strong>{pla:.1} g</strong></div>
  </div>
<script>
const V = {v_arr}, T = {t_arr}, BED = {bed_vis:.2}, MINY = {miny:.3};
const NAME = "{slug}";
const c = document.getElementById('c'), ctx = c.getContext('2d');
let yaw = 0.72, pitch = 0.44, zoom = {init_zoom:.4}, spin = true, showBed = true, mode = 'solid';
let dragging = false, lx = 0, ly = 0;

function toggle(k, btn) {{
  if (k === 'spin') spin = !spin;
  if (k === 'bed') showBed = !showBed;
  btn.classList.toggle('active');
}}
function setMode(m) {{
  mode = m;
  ['bSolid','bWire','bOver','bNorm'].forEach(id => document.getElementById(id).classList.remove('active'));
  document.getElementById(m === 'solid' ? 'bSolid' : m === 'wire' ? 'bWire' : m === 'overhang' ? 'bOver' : 'bNorm').classList.add('active');
}}

function dlBlob(name, blob) {{ const a = document.createElement('a'); a.href = URL.createObjectURL(blob); a.download = name; a.click(); }}
function dlOBJ() {{
  let s = '# Aleph x Sculta-Pipe OBJ\\n';
  for (let i = 0; i < V.length; i += 3) s += `v ${{V[i]}} ${{V[i+1]}} ${{V[i+2]}}\\n`;
  for (let i = 0; i < T.length; i += 3) s += `f ${{T[i]+1}} ${{T[i+1]+1}} ${{T[i+2]+1}}\\n`;
  dlBlob(NAME + '.obj', new Blob([s], {{type:'text/plain'}}));
}}
function dlSTL() {{
  const nT = T.length / 3;
  const buf = new ArrayBuffer(84 + nT * 50), dv = new DataView(buf);
  dv.setUint32(80, nT, true);
  let off = 84;
  for (let i = 0; i < nT; i++) {{
    const a=T[i*3]*3, b=T[i*3+1]*3, d=T[i*3+2]*3;
    off += 12;
    for (const k of [a,b,d]) {{ dv.setFloat32(off,V[k],true); dv.setFloat32(off+4,V[k+1],true); dv.setFloat32(off+8,V[k+2],true); off += 12; }}
    off += 2;
  }}
  dlBlob(NAME + '.stl', new Blob([buf], {{type:'application/octet-stream'}}));
}}

c.addEventListener('pointerdown', e => {{ dragging = true; spin = false; bSpin.classList.remove('active'); lx = e.clientX; ly = e.clientY; }});
addEventListener('pointerup', () => dragging = false);
addEventListener('pointermove', e => {{
  if (!dragging) return;
  yaw += (e.clientX - lx) * 0.01;
  pitch = Math.max(-1.45, Math.min(1.45, pitch + (e.clientY - ly) * 0.01));
  lx = e.clientX; ly = e.clientY;
}});
c.addEventListener('wheel', e => {{ e.preventDefault(); zoom *= (e.deltaY > 0 ? 0.92 : 1.09); }}, {{passive: false}});

function projPt(x, y, z, cy, sy, cp, sp, W, H) {{
  const x1 = x*cy + z*sy, z1 = -x*sy + z*cy;
  const y2 = y*cp - z1*sp, z2 = y*sp + z1*cp;
  const persp = 3.2 / Math.max(0.6, 3.2 - z2 * (zoom / 360));
  return [W/2 + x1 * zoom * persp, H/2 - y2 * zoom * persp + 20, x1, y2, z2];
}}

function draw() {{
  if (spin) yaw += 0.008;
  const W = c.width, H = c.height;
  ctx.clearRect(0, 0, W, H);
  const cy = Math.cos(yaw), sy = Math.sin(yaw), cp = Math.cos(pitch), sp = Math.sin(pitch);

  // Sculta print-bed grid at build plate height
  if (showBed) {{
    ctx.strokeStyle = 'rgba(56,189,248,0.16)';
    ctx.lineWidth = 1;
    const step = BED / 5;
    for (let k = -BED; k <= BED + 0.01; k += step) {{
      const p1 = projPt(k, MINY, -BED, cy, sy, cp, sp, W, H);
      const p2 = projPt(k, MINY, BED, cy, sy, cp, sp, W, H);
      ctx.beginPath(); ctx.moveTo(p1[0], p1[1]); ctx.lineTo(p2[0], p2[1]); ctx.stroke();
      const p3 = projPt(-BED, MINY, k, cy, sy, cp, sp, W, H);
      const p4 = projPt(BED, MINY, k, cy, sy, cp, sp, W, H);
      ctx.beginPath(); ctx.moveTo(p3[0], p3[1]); ctx.lineTo(p4[0], p4[1]); ctx.stroke();
    }}
  }}

  const nV = V.length / 3;
  const px = new Float32Array(nV), py = new Float32Array(nV), pz = new Float32Array(nV);
  const rx = new Float32Array(nV), ry = new Float32Array(nV), rz = new Float32Array(nV);
  for (let i = 0; i < nV; i++) {{
    const p = projPt(V[i*3], V[i*3+1], V[i*3+2], cy, sy, cp, sp, W, H);
    px[i]=p[0]; py[i]=p[1]; rx[i]=p[2]; ry[i]=p[3]; rz[i]=p[4]; pz[i]=p[4];
  }}

  const nT = T.length / 3;
  const faces = [];
  for (let i = 0; i < nT; i++) {{
    const a=T[i*3], b=T[i*3+1], d=T[i*3+2];
    const ux=rx[b]-rx[a], uy=ry[b]-ry[a], uz=rz[b]-rz[a];
    const vx=rx[d]-rx[a], vy=ry[d]-ry[a], vz=rz[d]-rz[a];
    let nx=uy*vz-uz*vy, ny=uz*vx-ux*vz, nz=ux*vy-uy*vx;
    const nl = Math.hypot(nx,ny,nz) || 1;
    nx/=nl; ny/=nl; nz/=nl;
    if (nz < -0.15 && mode !== 'wire') continue;
    // World-space Y normal for overhang highlight
    const wux=V[b*3]-V[a*3], wuy=V[b*3+1]-V[a*3+1], wuz=V[b*3+2]-V[a*3+2];
    const wvx=V[d*3]-V[a*3], wvy=V[d*3+1]-V[a*3+1], wvz=V[d*3+2]-V[a*3+2];
    const wny = (wuz*wvx - wux*wvz) / (Math.hypot(wuy*wvz-wuz*wvy, wuz*wvx-wux*wvz, wux*wvy-wuy*wvx) || 1);
    const wy = (V[a*3+1]+V[b*3+1]+V[d*3+1])/3;
    const over = (wy > MINY + 0.35 && wny < -0.7071);
    faces.push({{a,b,d,z:(pz[a]+pz[b]+pz[d])/3,nx,ny,nz,over}});
  }}
  faces.sort((p,q)=>p.z-q.z);

  for (const f of faces) {{
    ctx.beginPath();
    ctx.moveTo(px[f.a], py[f.a]); ctx.lineTo(px[f.b], py[f.b]); ctx.lineTo(px[f.d], py[f.d]);
    ctx.closePath();
    if (mode === 'wire') {{
      ctx.strokeStyle = 'rgba(56,189,248,0.58)'; ctx.lineWidth = 0.7; ctx.stroke();
    }} else if (mode === 'norm') {{
      ctx.fillStyle = `rgb(${{Math.floor((f.nx*0.5+0.5)*255)}},${{Math.floor((f.ny*0.5+0.5)*255)}},${{Math.floor((f.nz*0.5+0.5)*255)}})`;
      ctx.fill();
    }} else {{
      const diff = Math.max(0.1, f.nx*0.5 + f.ny*0.64 + f.nz*0.58);
      const spec = Math.pow(Math.max(0, f.nx*0.28 + f.ny*0.38 + f.nz*0.88), 16) * 0.55;
      if (mode === 'overhang' && f.over) {{
        ctx.fillStyle = `rgb(${{Math.min(255,Math.floor(170+diff*85))}},${{Math.floor(45+diff*30)}},${{Math.floor(60+diff*30)}})`;
      }} else {{
        const rim = Math.pow(1 - Math.abs(f.nz), 2.5) * 0.4;
        ctx.fillStyle = `rgb(${{Math.min(255,Math.floor(32+diff*62+rim*110+spec*200))}},${{Math.min(255,Math.floor(48+diff*136+rim*170+spec*210))}},${{Math.min(255,Math.floor(84+diff*198+rim*240+spec*255))}})`;
      }}
      ctx.fill();
    }}
  }}
  requestAnimationFrame(draw);
}}
draw();
</script>
</body>
</html>
"#,
            title = html_escape(&self.name),
            slug = crate::domains::js_str(&self.name.to_lowercase().replace(' ', "_")),
            accent = crate::domains::sanitize_css_color(&self.accent, "#38bdf8"),
            wt_badge = wt_badge,
            wt_color = wt_color,
            nm = mr.non_manifold_edges,
            be = mr.boundary_edges,
            fit_badge = fit_badge,
            proved = report.proved_count(),
            units = html_escape(&self.units),
            sx = mr.size_x,
            sy = mr.size_y,
            sz = mr.size_z,
            euler = mr.euler,
            genus = mr.genus,
            verts = mr.verts,
            tris = mr.tris,
            vol = mr.volume.abs(),
            over = mr.overhang_pct,
            pla = mr.pla_grams_est,
            bed_vis = bed_vis,
            miny = mr.bbox_min.y,
            init_zoom = init_zoom,
            v_arr = v_arr,
            t_arr = t_arr,
        )
    }
}

fn sd_box(p: Vec3, hx: f64, hy: f64, hz: f64, r: f64) -> f64 {
    let qx = p.x.abs() - hx + r;
    let qy = p.y.abs() - hy + r;
    let qz = p.z.abs() - hz + r;
    Vec3::new(qx.max(0.0), qy.max(0.0), qz.max(0.0)).len() + qx.max(qy.max(qz)).min(0.0) - r
}

fn sd_cyl_y(p: Vec3, r: f64, hy: f64) -> f64 {
    let dx = (p.x * p.x + p.z * p.z).sqrt() - r;
    let dy = p.y.abs() - hy;
    dx.max(dy).min(0.0) + (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt()
}

fn sd_cyl_z(p: Vec3, r: f64, hz: f64) -> f64 {
    let dx = (p.x * p.x + p.y * p.y).sqrt() - r;
    let dz = p.z.abs() - hz;
    dx.max(dz).min(0.0) + (dx.max(0.0).powi(2) + dz.max(0.0).powi(2)).sqrt()
}

fn eval_sdf(expr: &Expr, p: Vec3) -> f64 {
    match &expr.kind {
        ExprKind::NamedCall { name, args } => match name.as_str() {
            "sphere" => p.len() - get_arg_num(args, "r", 0).unwrap_or(1.0),
            "box" => {
                let hx = get_arg_num(args, "x", 0).unwrap_or(1.0) * 0.5;
                let hy = get_arg_num(args, "y", 1).unwrap_or(hx * 2.0) * 0.5;
                let hz = get_arg_num(args, "z", 2).unwrap_or(hx * 2.0) * 0.5;
                sd_box(p, hx, hy, hz, 0.0)
            }
            "round_box" => {
                // Can be called as primitive `round_box(x, y, z, r)` OR piped `box(...) | round_box(r)`
                if args.len() == 2 {
                    let r = get_arg_num(args, "r", 1).unwrap_or(0.2);
                    eval_sdf(&args[0].value, p) - r
                } else {
                    let hx = get_arg_num(args, "x", 0).unwrap_or(1.0) * 0.5;
                    let hy = get_arg_num(args, "y", 1).unwrap_or(hx * 2.0) * 0.5;
                    let hz = get_arg_num(args, "z", 2).unwrap_or(hx * 2.0) * 0.5;
                    let r = get_arg_num(args, "r", 3).unwrap_or(0.1);
                    sd_box(p, hx, hy, hz, r.min(hx).min(hy).min(hz))
                }
            }
            "torus" => {
                let r1 = get_arg_num(args, "major", 0).unwrap_or(1.0);
                let r2 = get_arg_num(args, "minor", 1).unwrap_or(0.25);
                let qx = (p.x * p.x + p.z * p.z).sqrt() - r1;
                (qx * qx + p.y * p.y).sqrt() - r2
            }
            "cylinder" | "cyl" => {
                let r = get_arg_num(args, "r", 0).unwrap_or(0.5);
                let h = get_arg_num(args, "h", 1).unwrap_or(1.0) * 0.5;
                sd_cyl_y(p, r, h)
            }
            "cone" => {
                let r = get_arg_num(args, "r", 0).unwrap_or(0.6);
                let h = get_arg_num(args, "h", 1).unwrap_or(1.2);
                let k = (p.y + h * 0.5) / h;
                let rr = r * (1.0 - k.clamp(0.0, 1.0));
                let dx = (p.x * p.x + p.z * p.z).sqrt() - rr;
                let dy = p.y.abs() - h * 0.5;
                dx.max(dy).min(0.0) + (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt()
            }
            "hex_prism" => {
                let r = get_arg_num(args, "r", 0).unwrap_or(0.8);
                let h = get_arg_num(args, "h", 1).unwrap_or(1.0) * 0.5;
                let kx = -0.8660254f64;
                let ky = 0.5f64;
                let kz = 0.5773503f64;
                let mut qx = p.x.abs();
                let mut qz = p.z.abs();
                let dot = kx * qx + ky * qz;
                if dot < 0.0 { qx -= 2.0 * dot * kx; qz -= 2.0 * dot * ky; }
                let d_xz = Vec3::new(qx - qx.clamp(-kz * r, kz * r), qz - r, 0.0).len() * (qz - r).signum();
                let d_y = p.y.abs() - h;
                d_xz.max(d_y).min(0.0) + (d_xz.max(0.0).powi(2) + d_y.max(0.0).powi(2)).sqrt()
            }
            "gear" => {
                let teeth = get_arg_num(args, "teeth", 0).unwrap_or(10.0).max(4.0);
                let r = get_arg_num(args, "r", 1).unwrap_or(1.0);
                let h = get_arg_num(args, "h", 2).unwrap_or(0.4) * 0.5;
                let ang = p.z.atan2(p.x);
                let tooth = ((ang * teeth).cos() * 3.0).clamp(-1.0, 1.0) * (r * 0.14);
                let outer = sd_cyl_y(p, r + tooth, h);
                let bore = sd_cyl_y(p, r * 0.3, h + 1.0);
                outer.max(-bore)
            }
            "octahedron" | "oct" => {
                let s = get_arg_num(args, "s", 0).unwrap_or(1.0);
                (p.x.abs() + p.y.abs() + p.z.abs() - s) * 0.57735027
            }
            "capsule" => {
                let h = get_arg_num(args, "h", 0).unwrap_or(1.0) * 0.5;
                let r = get_arg_num(args, "r", 1).unwrap_or(0.3);
                let py = p.y - p.y.clamp(-h, h);
                Vec3::new(p.x, py, p.z).len() - r
            }
            // Sculta Flagship Parametric Templates (millimeter-accurate!)
            "gridfinity_bin" => {
                let cols = get_arg_num(args, "cols", 0).unwrap_or(2.0).max(1.0);
                let rows = get_arg_num(args, "rows", 1).unwrap_or(1.0).max(1.0);
                let h = get_arg_num(args, "height", 2).unwrap_or(42.0);
                let wall = get_arg_num(args, "wall", 3).unwrap_or(2.4);
                let w = cols * 42.0 - 0.5; // exact Gridfinity 0.5 mm clearance
                let d = rows * 42.0 - 0.5;
                let outer = sd_box(p, w * 0.5, h * 0.5, d * 0.5, 2.2);
                let inner_p = Vec3::new(p.x, p.y - 4.0, p.z);
                let inner = sd_box(inner_p, (w * 0.5 - wall).max(1.0), h * 0.5, (d * 0.5 - wall).max(1.0), 1.4);
                let mut res = outer.max(-inner);
                // 4 corner recessed magnet pockets (6.2 mm dia, 2.4 mm deep) on bottom face
                let fx = (cols - 1.0) * 21.0 + 13.0;
                let fz = (rows - 1.0) * 21.0 + 13.0;
                for sx in [-1.0, 1.0] {
                    for sz in [-1.0, 1.0] {
                        let mp = Vec3::new(p.x - sx * fx, p.y + h * 0.5 - 1.0, p.z - sz * fz);
                        res = res.max(-sd_cyl_y(mp, 3.1, 1.6));
                    }
                }
                res
            }
            "cable_clip" => {
                let slots = get_arg_num(args, "slots", 0).unwrap_or(3.0).max(1.0);
                let cr = get_arg_num(args, "cable_r", 1).unwrap_or(2.8);
                let desk = get_arg_num(args, "desk", 2).unwrap_or(18.0);
                let w = slots * (cr * 3.2) + 8.0;
                let h = desk + 12.0;
                let d = 16.0;
                let mut m = sd_box(p, w * 0.5, h * 0.5, d * 0.5, 1.5);
                // Desk edge gap slot
                m = m.max(-sd_box(Vec3::new(p.x, p.y + 3.0, p.z + 2.5), w, desk * 0.5, d * 0.5, 0.5));
                // Cable retention channels on top
                for i in 0..(slots as usize) {
                    let ox = -((slots - 1.0) * cr * 1.6) + (i as f64) * cr * 3.2;
                    m = m.max(-sd_cyl_z(Vec3::new(p.x - ox, p.y - h * 0.5 + cr, p.z), cr, d));
                }
                m
            }
            "esp32_case" => {
                let w = get_arg_num(args, "w", 0).unwrap_or(60.0);
                let d = get_arg_num(args, "d", 1).unwrap_or(34.0);
                let h = get_arg_num(args, "h", 2).unwrap_or(20.0);
                let wall = get_arg_num(args, "wall", 3).unwrap_or(2.2);
                let outer = sd_box(p, w * 0.5, h * 0.5, d * 0.5, 2.0);
                let inner = sd_box(Vec3::new(p.x, p.y - wall, p.z), w * 0.5 - wall, h * 0.5, d * 0.5 - wall, 1.0);
                let usb = sd_box(Vec3::new(p.x + w * 0.5, p.y + 2.0, p.z), wall * 3.0, 4.0, 6.0, 0.8);
                let mut res = outer.max(-inner).max(-usb);
                // 4 internal mounting bosses
                for sx in [-1.0, 1.0] {
                    for sz in [-1.0, 1.0] {
                        let bp = Vec3::new(p.x - sx * (w * 0.5 - wall - 3.5), p.y + h * 0.5 - 4.0, p.z - sz * (d * 0.5 - wall - 3.5));
                        res = res.min(sd_cyl_y(bp, 2.6, 3.8));
                    }
                }
                res
            }
            // Sculta Modifiers (piped: `x | op(...)`)
            "bevel" | "offset" if args.len() >= 2 => {
                let r = get_arg_num(args, "r", 1).unwrap_or(0.1);
                eval_sdf(&args[0].value, p) - r
            }
            "shell" if args.len() >= 2 => {
                let t = get_arg_num(args, "t", 1).unwrap_or(1.5).max(0.1) * 0.5;
                eval_sdf(&args[0].value, p).abs() - t
            }
            "open_top" if args.len() >= 2 => {
                let wall = get_arg_num(args, "wall", 1).unwrap_or(2.0).max(0.1);
                let base_y = get_arg_num(args, "base", 2).unwrap_or(0.0);
                let d_out = eval_sdf(&args[0].value, p);
                let d_in = eval_sdf(&args[0].value, Vec3::new(p.x, p.y - wall, p.z)) + wall;
                let cut_plane = -(p.y - base_y);
                d_out.max(-(d_in.max(cut_plane)))
            }
            "union" | "add" if args.len() >= 2 => {
                args.iter().map(|a| eval_sdf(&a.value, p)).fold(f64::INFINITY, f64::min)
            }
            "sub" | "subtract" | "cut" if args.len() >= 2 => {
                let mut a = eval_sdf(&args[0].value, p);
                for b_arg in &args[1..] {
                    a = a.max(-eval_sdf(&b_arg.value, p));
                }
                a
            }
            "intersect" if args.len() >= 2 => {
                let a = eval_sdf(&args[0].value, p);
                let b = eval_sdf(&args[1].value, p);
                a.max(b)
            }
            "smooth_union" | "smooth_add" if args.len() >= 3 => {
                // Works both as `smooth_union(k, a, b)` and piped `a | smooth_add(b, k)`
                let (d_init, k, start_idx) = if matches!(args[0].value.kind, ExprKind::Int(_, _) | ExprKind::Float(_, _)) {
                    (eval_sdf(&args[1].value, p), get_arg_num(args, "k", 0).unwrap_or(0.25).max(1e-4), 2)
                } else {
                    (eval_sdf(&args[0].value, p), get_arg_num(args, "k", 2).unwrap_or(0.25).max(1e-4), 1)
                };
                let mut d = d_init;
                for a in &args[start_idx..] {
                    if a.key.as_deref() == Some("k") { continue; }
                    if matches!(a.value.kind, ExprKind::Int(_, _) | ExprKind::Float(_, _)) { continue; }
                    let b = eval_sdf(&a.value, p);
                    let h = (0.5 + 0.5 * (b - d) / k).clamp(0.0, 1.0);
                    d = b * (1.0 - h) + d * h - k * h * (1.0 - h);
                }
                d
            }
            "smooth_cut" if args.len() >= 3 => {
                let d1 = eval_sdf(&args[0].value, p);
                let d2 = eval_sdf(&args[1].value, p);
                let k = get_arg_num(args, "k", 2).unwrap_or(0.2).max(1e-4);
                let h = (0.5 - 0.5 * (d1 + d2) / k).clamp(0.0, 1.0);
                d1 * (1.0 - h) + (-d2) * h + k * h * (1.0 - h)
            }
            "translate" | "move" if args.len() >= 4 => {
                let tx = get_arg_num(args, "x", 1).unwrap_or(0.0);
                let ty = get_arg_num(args, "y", 2).unwrap_or(0.0);
                let tz = get_arg_num(args, "z", 3).unwrap_or(0.0);
                eval_sdf(&args[0].value, p.sub(Vec3::new(tx, ty, tz)))
            }
            "scale" if args.len() >= 2 => {
                let s = get_arg_num(args, "s", 1).unwrap_or(1.0).max(1e-4);
                eval_sdf(&args[0].value, p.scale(1.0 / s)) * s
            }
            "rotate_x" if args.len() >= 2 => {
                let a = -get_arg_num(args, "a", 1).unwrap_or(0.0);
                let (s, c) = a.sin_cos();
                eval_sdf(&args[0].value, Vec3::new(p.x, p.y * c - p.z * s, p.y * s + p.z * c))
            }
            "rotate_y" if args.len() >= 2 => {
                let a = -get_arg_num(args, "a", 1).unwrap_or(0.0);
                let (s, c) = a.sin_cos();
                eval_sdf(&args[0].value, Vec3::new(p.x * c + p.z * s, p.y, -p.x * s + p.z * c))
            }
            "rotate_z" if args.len() >= 2 => {
                let a = -get_arg_num(args, "a", 1).unwrap_or(0.0);
                let (s, c) = a.sin_cos();
                eval_sdf(&args[0].value, Vec3::new(p.x * c - p.y * s, p.x * s + p.y * c, p.z))
            }
            "twist" if args.len() >= 2 => {
                let k = get_arg_num(args, "k", 1).unwrap_or(0.8);
                let (s, c) = (k * p.y).sin_cos();
                eval_sdf(&args[0].value, Vec3::new(c * p.x - s * p.z, p.y, s * p.x + c * p.z))
            }
            "mirror_x" if !args.is_empty() => eval_sdf(&args[0].value, Vec3::new(p.x.abs(), p.y, p.z)),
            "mirror_y" if !args.is_empty() => eval_sdf(&args[0].value, Vec3::new(p.x, p.y.abs(), p.z)),
            "mirror_z" if !args.is_empty() => eval_sdf(&args[0].value, Vec3::new(p.x, p.y, p.z.abs())),
            "array_x" if args.len() >= 3 => {
                let count = get_arg_num(args, "n", 1).unwrap_or(3.0).clamp(1.0, 12.0) as usize;
                let spacing = get_arg_num(args, "step", 2).unwrap_or(1.5);
                let mut best = f64::INFINITY;
                let start = -0.5 * (count as f64 - 1.0) * spacing;
                for i in 0..count {
                    best = best.min(eval_sdf(&args[0].value, Vec3::new(p.x - (start + i as f64 * spacing), p.y, p.z)));
                }
                best
            }
            "radial" if args.len() >= 3 => {
                let count = get_arg_num(args, "n", 1).unwrap_or(6.0).clamp(2.0, 24.0) as usize;
                let radius = get_arg_num(args, "r", 2).unwrap_or(1.0);
                let mut best = f64::INFINITY;
                for i in 0..count {
                    let a = (i as f64) * std::f64::consts::TAU / (count as f64);
                    let q = Vec3::new(p.x - a.cos() * radius, p.y, p.z - a.sin() * radius);
                    best = best.min(eval_sdf(&args[0].value, q));
                }
                best
            }
            "align_z0" if !args.is_empty() => eval_sdf(&args[0].value, p), // grounded post-mesh
            _ => p.len() - 0.8,
        },
        _ => p.len() - 0.8,
    }
}

fn sdf_normal(expr: &Expr, p: Vec3, eps: f64) -> Vec3 {
    let dx = eval_sdf(expr, Vec3::new(p.x + eps, p.y, p.z)) - eval_sdf(expr, Vec3::new(p.x - eps, p.y, p.z));
    let dy = eval_sdf(expr, Vec3::new(p.x, p.y + eps, p.z)) - eval_sdf(expr, Vec3::new(p.x, p.y - eps, p.z));
    let dz = eval_sdf(expr, Vec3::new(p.x, p.y, p.z + eps)) - eval_sdf(expr, Vec3::new(p.x, p.y, p.z - eps));
    Vec3::new(dx, dy, dz).norm()
}

/// Extract watertight triangle mesh using Marching Tetrahedra (6 tets/cube) with vertex dedup
/// and BFS half-edge winding propagation for guaranteed consistent outward orientation.
pub fn build_mesh(d: &DomainDecl) -> MeshData {
    let mut warnings: Vec<String> = Vec::new();
    let raw_res = get_prop_num(&d.entries, "resolution").unwrap_or(28.0);
    if raw_res > 64.0 {
        warnings.push(format!("resolution {:.0} exceeds max 64; clamped to 64", raw_res));
    } else if raw_res < 4.0 {
        warnings.push(format!("resolution {:.0} below min 4; clamped to 4", raw_res));
    }
    let res = raw_res.clamp(4.0, 64.0) as usize;
    let bounds = get_prop_num(&d.entries, "bounds").unwrap_or(2.0).clamp(0.5, 250.0);
    let accent = crate::domains::sanitize_css_color(
        &get_prop_str(&d.entries, "accent").unwrap_or_else(|| "#38bdf8".into()),
        "#38bdf8",
    );
    let units = get_prop_str(&d.entries, "units").unwrap_or_else(|| if bounds > 8.0 { "mm".into() } else { "unit".into() });
    let strict = get_prop_str(&d.entries, "strict").map(|s| s == "true").unwrap_or(false);

    let mut bed_x = 256.0;
    let mut bed_y = 256.0;
    for e in &d.entries {
        if let DomainEntry::Prop { key, value, .. } = e {
            if key == "bed" {
                if let ExprKind::List(es) = &value.kind {
                    if let (Some(a), Some(b)) = (es.first().and_then(crate::sym::as_num), es.get(1).and_then(crate::sym::as_num)) {
                        bed_x = a; bed_y = b;
                    }
                }
            }
        }
    }

    let shape_expr = d.entries.iter().find_map(|e| match e {
        DomainEntry::Prop { key, value, .. } if key == "shape" => Some(value),
        _ => None,
    });
    let default_shape = Expr::new(ExprKind::NamedCall { name: "sphere".into(), args: Vec::new() }, d.span);
    let sdf = shape_expr.unwrap_or(&default_shape);

    let step = (bounds * 2.0) / (res as f64);
    let eps = (step * 0.05).max(0.002);
    let n = res + 1;
    let mut grid = vec![0.0f64; n * n * n];
    let idx = |x: usize, y: usize, z: usize| (z * n + y) * n + x;
    let pos = |x: usize, y: usize, z: usize| {
        Vec3::new(-bounds + x as f64 * step, -bounds + y as f64 * step, -bounds + z as f64 * step)
    };

    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                grid[idx(x, y, z)] = eval_sdf(sdf, pos(x, y, z));
            }
        }
    }

    let quant_scale = (2000.0 / bounds).max(50.0);
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut vmap: HashMap<(i32, i32, i32), u32> = HashMap::new();

    let tets: [[usize; 4]; 6] = [
        [0, 5, 1, 6], [0, 1, 2, 6], [0, 2, 3, 6],
        [0, 3, 7, 6], [0, 7, 4, 6], [0, 4, 5, 6],
    ];
    let offsets: [(usize, usize, usize); 8] = [
        (0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0),
        (0, 0, 1), (1, 0, 1), (1, 1, 1), (0, 1, 1),
    ];

    let interp = |p1: Vec3, p2: Vec3, v1: f64, v2: f64| -> Vec3 {
        let denom = v2 - v1;
        if denom.abs() < 1e-12 { p1 } else { p1.lerp(p2, (-v1 / denom).clamp(0.0, 1.0)) }
    };

    let mut push_tri = |a: Vec3, b: Vec3, c: Vec3| {
        let mut get_id = |p: Vec3| -> u32 {
            let key = (
                (p.x * quant_scale).round() as i32,
                (p.y * quant_scale).round() as i32,
                (p.z * quant_scale).round() as i32,
            );
            if let Some(&id) = vmap.get(&key) {
                return id;
            }
            let id = vertices.len() as u32;
            vertices.push(p);
            normals.push(sdf_normal(sdf, p, eps));
            vmap.insert(key, id);
            id
        };
        let ia = get_id(a);
        let ib = get_id(b);
        let ic = get_id(c);
        if ia == ib || ib == ic || ia == ic { return; }
        let fnrm = b.sub(a).cross(c.sub(a));
        let avg = normals[ia as usize].add(normals[ib as usize]).add(normals[ic as usize]);
        if fnrm.dot(avg) >= 0.0 {
            triangles.push([ia, ib, ic]);
        } else {
            triangles.push([ia, ic, ib]);
        }
    };

    for z in 0..res {
        for y in 0..res {
            for x in 0..res {
                let mut cp = [Vec3::new(0.0, 0.0, 0.0); 8];
                let mut cv = [0.0f64; 8];
                let mut all_in = true;
                let mut all_out = true;
                for c in 0..8 {
                    let (ox, oy, oz) = offsets[c];
                    cp[c] = pos(x + ox, y + oy, z + oz);
                    let v = grid[idx(x + ox, y + oy, z + oz)];
                    cv[c] = v;
                    if v < 0.0 { all_out = false; } else { all_in = false; }
                }
                if all_in || all_out { continue; }
                for tet in &tets {
                    let mut inside = Vec::with_capacity(4);
                    let mut outside = Vec::with_capacity(4);
                    for &k in tet {
                        if cv[k] < 0.0 { inside.push(k); } else { outside.push(k); }
                    }
                    match (inside.len(), outside.len()) {
                        (1, 3) => {
                            let i0 = inside[0];
                            push_tri(
                                interp(cp[i0], cp[outside[0]], cv[i0], cv[outside[0]]),
                                interp(cp[i0], cp[outside[1]], cv[i0], cv[outside[1]]),
                                interp(cp[i0], cp[outside[2]], cv[i0], cv[outside[2]]),
                            );
                        }
                        (3, 1) => {
                            let o0 = outside[0];
                            push_tri(
                                interp(cp[o0], cp[inside[0]], cv[o0], cv[inside[0]]),
                                interp(cp[o0], cp[inside[2]], cv[o0], cv[inside[2]]),
                                interp(cp[o0], cp[inside[1]], cv[o0], cv[inside[1]]),
                            );
                        }
                        (2, 2) => {
                            let (i0, i1) = (inside[0], inside[1]);
                            let (o0, o1) = (outside[0], outside[1]);
                            let a = interp(cp[i0], cp[o0], cv[i0], cv[o0]);
                            let b = interp(cp[i0], cp[o1], cv[i0], cv[o1]);
                            let c = interp(cp[i1], cp[o0], cv[i1], cv[o0]);
                            let d = interp(cp[i1], cp[o1], cv[i1], cv[o1]);
                            push_tri(a, b, d);
                            push_tri(a, d, c);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // Ground mesh flush to build plate Y=0 if align_z0 is used anywhere in shape
    let ground_it = crate::printer::format_expr_str(sdf).contains("align_z0");
    if ground_it && !vertices.is_empty() {
        let min_y = vertices.iter().map(|v| v.y).fold(f64::INFINITY, f64::min);
        for v in &mut vertices {
            v.y -= min_y;
        }
    }

    // Enforce consistent outward winding per connected component using BFS over half-edges
    // plus signed-volume orientation check (fixes flipped faces at sharp corners/thin walls).
    orient_mesh_consistently(&vertices, &mut triangles, &mut normals);

    MeshData { name: d.name.clone(), vertices, normals, triangles, accent, units, bed_x, bed_y, strict, warnings }
}

fn orient_mesh_consistently(vertices: &[Vec3], triangles: &mut [[u32; 3]], normals: &mut [Vec3]) {
    use std::collections::VecDeque;
    if triangles.is_empty() {
        return;
    }
    // Map undirected edge (min, max) -> list of (tri_idx, raw_dir) where raw_dir = (u < v).
    let mut edge_adj: HashMap<(u32, u32), Vec<(usize, bool)>> = HashMap::with_capacity(triangles.len() * 2);
    for (ti, t) in triangles.iter().enumerate() {
        for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (key, dir) = if u < v { ((u, v), true) } else { ((v, u), false) };
            edge_adj.entry(key).or_default().push((ti, dir));
        }
    }

    let mut visited = vec![false; triangles.len()];
    let mut flipped = vec![false; triangles.len()];
    let mut comp = Vec::new();
    let mut queue = VecDeque::new();

    for start in 0..triangles.len() {
        if visited[start] {
            continue;
        }
        visited[start] = true;
        flipped[start] = false;
        comp.clear();
        queue.push_back(start);

        while let Some(ti) = queue.pop_front() {
            comp.push(ti);
            let t = triangles[ti];
            for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (key, raw_i) = if u < v { ((u, v), true) } else { ((v, u), false) };
                let eff_i = raw_i ^ flipped[ti];
                if let Some(nbrs) = edge_adj.get(&key) {
                    if nbrs.len() != 2 {
                        continue; // Skip boundary/non-manifold edges during propagation
                    }
                    for &(tj, raw_j) in nbrs {
                        if tj == ti || visited[tj] {
                            continue;
                        }
                        // Consistent orientation across shared edge requires opposite traversal directions
                        flipped[tj] = raw_j == eff_i;
                        visited[tj] = true;
                        queue.push_back(tj);
                    }
                }
            }
        }

        // Compute component signed volume; if negative, invert the entire component so normals point outward
        let mut comp_vol = 0.0;
        for &ti in &comp {
            let mut t = triangles[ti];
            if flipped[ti] {
                t.swap(1, 2);
            }
            let a = vertices[t[0] as usize];
            let b = vertices[t[1] as usize];
            let c = vertices[t[2] as usize];
            comp_vol += a.dot(b.cross(c)) / 6.0;
        }
        if comp_vol < 0.0 {
            for &ti in &comp {
                flipped[ti] = !flipped[ti];
            }
        }
    }

    for (ti, t) in triangles.iter_mut().enumerate() {
        if flipped[ti] {
            t.swap(1, 2);
        }
    }

    // Recompute area-weighted smooth vertex normals to match oriented triangle winding
    let mut acc = vec![Vec3::new(0.0, 0.0, 0.0); vertices.len()];
    for t in triangles.iter() {
        let a = vertices[t[0] as usize];
        let b = vertices[t[1] as usize];
        let c = vertices[t[2] as usize];
        let fnrm = b.sub(a).cross(c.sub(a));
        acc[t[0] as usize] = acc[t[0] as usize].add(fnrm);
        acc[t[1] as usize] = acc[t[1] as usize].add(fnrm);
        acc[t[2] as usize] = acc[t[2] as usize].add(fnrm);
    }
    for (i, nrm) in normals.iter_mut().enumerate() {
        if acc[i].len() > 1e-12 {
            *nrm = acc[i].norm();
        }
    }
}
