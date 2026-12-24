// Sculta-Pipe Parametric 3D Printing Example inside Aleph!
// Emits: .obj, binary .stl, .3mf (OPC ZIP mm), ISO 10303-21 .step, 4-view .svg blueprint, and interactive 3D Print Studio HTML.

mesh "Gridfinity Bin 2x1" {
  units: "mm"
  bed: [256, 256]
  resolution: 32
  bounds: 48
  accent: "#38bdf8"
  strict: true
  shape: gridfinity_bin(cols: 2, rows: 1, height: 42, wall: 2.6) | align_z0()
}
