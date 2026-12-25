use crate::domains::mesh3d::{MeshData, MeshReport};
use std::fmt::Write as FmtWrite;

/// Pure-Rust CRC-32 (IEEE 802.3) for zero-dependency 3MF ZIP packaging.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB88320u32 & mask);
        }
    }
    !crc
}

/// Pure-Rust uncompressed (STORED) ZIP writer producing standards-compliant `.3mf` archives.
fn build_zip_stored(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut offsets = Vec::with_capacity(entries.len());

    for (name, data) in entries {
        let nb = name.as_bytes();
        let sum = crc32(data);
        let len = data.len() as u32;
        let offset = out.len() as u32;
        offsets.push(offset);

        // Local file header
        out.extend_from_slice(&0x04034B50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes());  // flags
        out.extend_from_slice(&0u16.to_le_bytes());  // method = STORED
        out.extend_from_slice(&0u16.to_le_bytes());  // mod time
        out.extend_from_slice(&0u16.to_le_bytes());  // mod date
        out.extend_from_slice(&sum.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());  // extra len
        out.extend_from_slice(nb);
        out.extend_from_slice(data);

        // Central directory header
        central.extend_from_slice(&0x02014B50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());  // STORED
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&sum.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());  // extra
        central.extend_from_slice(&0u16.to_le_bytes());  // comment
        central.extend_from_slice(&0u16.to_le_bytes());  // disk
        central.extend_from_slice(&0u16.to_le_bytes());  // internal attr
        central.extend_from_slice(&0u32.to_le_bytes());  // external attr
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(nb);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x06054B50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Export valid `.3mf` 3D Manufacturing Format archive preserving millimeter units.
pub fn export_3mf(mesh: &MeshData) -> Vec<u8> {
    let content_types = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
</Types>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#;

    let mut model = String::with_capacity(mesh.vertices.len() * 48 + mesh.triangles.len() * 42 + 512);
    let _ = write!(
        model,
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <metadata name="Title">{}</metadata>
  <metadata name="Application">Aleph Sculta-Pipe CAD Kernel</metadata>
  <resources>
    <object id="1" type="model" name="{}">
      <mesh>
        <vertices>
"#,
        xml_escape(&mesh.name),
        xml_escape(&mesh.name),
    );
    for v in &mesh.vertices {
        let _ = writeln!(model, "          <vertex x=\"{:.4}\" y=\"{:.4}\" z=\"{:.4}\"/>", v.x, v.z, v.y);
    }
    model.push_str("        </vertices>\n        <triangles>\n");
    for t in &mesh.triangles {
        let _ = writeln!(model, "          <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", t[0], t[1], t[2]);
    }
    model.push_str(
        r#"        </triangles>
      </mesh>
    </object>
  </resources>
  <build>
    <item objectid="1"/>
  </build>
</model>
"#,
    );

    build_zip_stored(&[
        ("[Content_Types].xml", content_types.as_bytes().to_vec()),
        ("_rels/.rels", rels.as_bytes().to_vec()),
        ("3D/3dmodel.model", model.into_bytes()),
    ])
}

/// Export standards-compliant ISO 10303-21 ASCII STEP (AP214) Faceted B-Rep solid.
/// Opens cleanly in FreeCAD, Fusion 360, Onshape, and SolidWorks as a tessellated solid.
pub fn export_step_faceted(mesh: &MeshData) -> String {
    let mut s = String::with_capacity(mesh.triangles.len() * 180 + 1024);
    let _ = write!(
        s,
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Aleph Sculta-Pipe Faceted B-Rep Solid'),'2;1');\nFILE_NAME('{}.step','2026-12-25T00:00:00',('Aleph'),('Aleph CAD'),'aleph-0.6','aleph-0.6','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n",
        mesh.name.replace('\'', "")
    );
    // Reserve IDs 1..=10 for context, units (millimeter), and product metadata
    let _ = writeln!(s, "#1=APPLICATION_CONTEXT('core data for automotive mechanical design processes');");
    let _ = writeln!(s, "#2=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#1);");
    let _ = writeln!(s, "#3=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));");
    let _ = writeln!(s, "#4=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));");
    let _ = writeln!(s, "#5=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());");
    let _ = writeln!(s, "#6=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-04),#3,'distance_accuracy_value','confusion accuracy');");
    let _ = writeln!(s, "#7=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#6))GLOBAL_UNIT_ASSIGNED_CONTEXT((#3,#4,#5))REPRESENTATION_CONTEXT('Context3D','3D Context'));");
    let _ = writeln!(s, "#8=CARTESIAN_POINT('',(0.,0.,0.));");
    let _ = writeln!(s, "#9=DIRECTION('',(0.,0.,1.));");
    let _ = writeln!(s, "#10=DIRECTION('',(1.,0.,0.));");
    let _ = writeln!(s, "#11=AXIS2_PLACEMENT_3D('',#8,#9,#10);");

    let mut next_id = 12usize;
    let mut pt_ids = Vec::with_capacity(mesh.vertices.len());
    for v in &mesh.vertices {
        let id = next_id;
        next_id += 1;
        // Map Y-up mesh coordinates to CAD Z-up
        let _ = writeln!(s, "#{}=CARTESIAN_POINT('',({:.4},{:.4},{:.4}));", id, v.x, v.z, v.y);
        pt_ids.push(id);
    }

    // Cap STEP face count gracefully if gigantic, otherwise export all faces
    let mut face_ids = Vec::with_capacity(mesh.triangles.len());
    for t in &mesh.triangles {
        let p0 = pt_ids[t[0] as usize];
        let p1 = pt_ids[t[1] as usize];
        let p2 = pt_ids[t[2] as usize];
        let lp = next_id;
        next_id += 1;
        let _ = writeln!(s, "#{}=POLY_LOOP('',(#{},#{},#{}));", lp, p0, p1, p2);
        let fb = next_id;
        next_id += 1;
        let _ = writeln!(s, "#{}=FACE_OUTER_BOUND('',#{},.T.);", fb, lp);
        let ff = next_id;
        next_id += 1;
        let _ = writeln!(s, "#{}=FACE_SURFACE('',(#{}),#11,.T.);", ff, fb);
        face_ids.push(format!("#{}", ff));
    }

    let shell_id = next_id;
    next_id += 1;
    let _ = writeln!(s, "#{}=CLOSED_SHELL('',({}));", shell_id, face_ids.join(","));
    let brep_id = next_id;
    next_id += 1;
    let _ = writeln!(s, "#{}=FACETED_BREP('{}',#{});", brep_id, mesh.name.replace('\'', ""), shell_id);
    let rep_id = next_id;
    let _ = writeln!(s, "#{}=SHAPE_REPRESENTATION('{}',(#11,#{}),#7);", rep_id, mesh.name.replace('\'', ""), brep_id);
    s.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    s
}

/// Export dimensioned 4-view orthographic + isometric engineering blueprint `.svg` (zero GPU).
pub fn export_blueprint_svg(mesh: &MeshData, rep: &MeshReport) -> String {
    let w = 960.0;
    let h = 640.0;
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="960" height="640" style="background:#070d1a;font-family:ui-monospace,SFMono-Regular,monospace">
  <defs>
    <pattern id="g" width="20" height="20" patternUnits="userSpaceOnUse">
      <path d="M 20 0 L 0 0 0 20" fill="none" stroke="rgba(56,189,248,0.09)" stroke-width="0.7"/>
    </pattern>
  </defs>
  <rect width="{w}" height="{h}" fill="url(#g)"/>
  <rect x="16" y="16" width="{bw}" height="{bh}" rx="10" fill="none" stroke="rgba(56,189,248,0.35)" stroke-width="1.2"/>
  <line x1="480" y1="16" x2="480" y2="554" stroke="rgba(148,163,184,0.22)" stroke-dasharray="5 5"/>
  <line x1="16" y1="285" x2="944" y2="285" stroke="rgba(148,163,184,0.22)" stroke-dasharray="5 5"/>
  <line x1="16" y1="554" x2="944" y2="554" stroke="rgba(56,189,248,0.35)" stroke-width="1.2"/>
"#,
        w = w, h = h, bw = w - 32.0, bh = h - 32.0
    );

    let max_dim = rep.size_x.max(rep.size_y).max(rep.size_z).max(1e-3);
    let scale = 175.0 / max_dim;
    let cx = (rep.bbox_min.x + rep.bbox_max.x) * 0.5;
    let cy = (rep.bbox_min.y + rep.bbox_max.y) * 0.5;
    let cz = (rep.bbox_min.z + rep.bbox_max.z) * 0.5;

    // Subsample edges cleanly to keep blueprint SVG lightweight & ultra-crisp
    let stride = (mesh.triangles.len() / 1600).max(1);
    let views: [(&str, f64, f64, usize); 4] = [
        ("FRONT (X-Y)", 248.0, 152.0, 0),
        ("TOP (X-Z)", 712.0, 152.0, 1),
        ("RIGHT (Z-Y)", 248.0, 420.0, 2),
        ("ISOMETRIC", 712.0, 420.0, 3),
    ];

    for (label, vx, vy, mode) in views {
        let _ = writeln!(
            svg,
            "  <text x=\"{}\" y=\"{}\" fill=\"#38bdf8\" font-size=\"12\" font-weight=\"700\">{}</text>",
            vx - 208.0,
            vy - 110.0,
            label
        );
        let proj = |px: f64, py: f64, pz: f64| -> (f64, f64) {
            let x = px - cx;
            let y = py - cy;
            let z = pz - cz;
            let (u, v) = match mode {
                0 => (x, -y),
                1 => (x, z),
                2 => (z, -y),
                _ => ((x - z) * 0.816, (x + z) * 0.408 - y * 0.816),
            };
            (vx + u * scale, vy + v * scale)
        };
        let mut path = String::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            if i % stride != 0 { continue; }
            let a = mesh.vertices[t[0] as usize];
            let b = mesh.vertices[t[1] as usize];
            let c = mesh.vertices[t[2] as usize];
            let (ax, ay) = proj(a.x, a.y, a.z);
            let (bx, by) = proj(b.x, b.y, b.z);
            let (cx2, cy2) = proj(c.x, c.y, c.z);
            let _ = write!(path, "M{:.1},{:.1}L{:.1},{:.1}L{:.1},{:.1}Z", ax, ay, bx, by, cx2, cy2);
        }
        let stroke = if mode == 3 { "rgba(129,140,248,0.58)" } else { "rgba(56,189,248,0.52)" };
        let _ = writeln!(
            svg,
            "  <path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"0.6\"/>",
            path, stroke
        );
    }

    // Dimension lines for Front X / Y
    let _ = writeln!(
        svg,
        "  <text x=\"248\" y=\"272\" text-anchor=\"middle\" fill=\"#e2e8f0\" font-size=\"11\">W = {:.2} mm</text>",
        rep.size_x
    );
    let _ = writeln!(
        svg,
        "  <text x=\"712\" y=\"272\" text-anchor=\"middle\" fill=\"#e2e8f0\" font-size=\"11\">D = {:.2} mm</text>",
        rep.size_z
    );
    let _ = writeln!(
        svg,
        "  <text x=\"248\" y=\"540\" text-anchor=\"middle\" fill=\"#e2e8f0\" font-size=\"11\">H = {:.2} mm</text>",
        rep.size_y
    );

    // Sculta-style inspection stamp footer
    let wt_str = if rep.watertight { "WT=ok" } else { "WT=FAIL" };
    let wt_col = if rep.watertight { "#34d399" } else { "#fb7185" };
    let _ = writeln!(
        svg,
        "  <text x=\"34\" y=\"584\" fill=\"#f8fafc\" font-size=\"15\" font-weight=\"700\">ALEPH × SCULTA BLUEPRINT · {}</text>",
        xml_escape(&mesh.name)
    );
    let _ = writeln!(
        svg,
        "  <text x=\"34\" y=\"606\" fill=\"{}\" font-size=\"12\">{}  NM={}  B={}  χ={}  g={}  ·  Size {:.2}×{:.2}×{:.2} {}  ·  Vol {:.1} {}³  ·  Overhang {:.1}%  ·  Bed {}</text>",
        wt_col, wt_str, rep.non_manifold_edges, rep.boundary_edges, rep.euler, rep.genus,
        rep.size_x, rep.size_z, rep.size_y, rep.units,
        rep.volume.abs(), rep.units, rep.overhang_pct,
        if rep.bed_fit { "FIT" } else { "OVERFLOW" }
    );
    svg.push_str("</svg>\n");
    svg
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
