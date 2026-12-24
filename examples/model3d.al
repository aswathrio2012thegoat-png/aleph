// Parametric 3D Signed Distance Field model -> emits real .obj, binary .stl, and interactive 3D HTML viewer

mesh "AeroCore" {
  resolution: 28
  bounds: 1.9
  accent: "#38bdf8"
  shape: smooth_union(0.22,
    sub(sphere(1.05), box(1.25, 1.25, 1.25)),
    torus(1.2, 0.22)
  )
}
