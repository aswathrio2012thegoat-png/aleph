// Sculta-Pipe chained operations demo: gear + center bore + bevel + align_z0

mesh "Spur Gear 12T" {
  units: "mm"
  bed: [256, 256]
  resolution: 30
  bounds: 28
  accent: "#a78bfa"
  shape: gear(teeth: 12, r: 19, h: 8) | cut(cyl(4.2, 20)) | align_z0()
}
