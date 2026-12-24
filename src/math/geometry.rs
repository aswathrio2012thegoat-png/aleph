//! Geometry: Euclidean/Analytic 2D & 3D, Shoelace area, Andrew Convex Hull,
//! Ray-Sphere intersection, Projective 4x4 homogeneous transforms, Non-Euclidean
//! (Poincare disk hyperbolic + spherical great-circle), Differential geometry
//! (Frenet-Serret curvature/torsion), and Simplicial Topology (Euler, Betti-0).

use crate::math::{MathError, MathResult};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f64,
    pub y: f64,
}

impl Vec2 {
    pub fn new(x: f64, y: f64) -> Self { Self { x, y } }
    pub fn dot(self, o: Vec2) -> f64 { self.x * o.x + self.y * o.y }
    pub fn cross(self, o: Vec2) -> f64 { self.x * o.y - self.y * o.x }
    pub fn norm(self) -> f64 { self.x.hypot(self.y) }
    pub fn dist(self, o: Vec2) -> f64 { (self.x - o.x).hypot(self.y - o.y) }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub fn new(x: f64, y: f64, z: f64) -> Self { Self { x, y, z } }
    pub fn add(self, o: Vec3) -> Vec3 { Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z) }
    pub fn sub(self, o: Vec3) -> Vec3 { Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z) }
    pub fn scale(self, s: f64) -> Vec3 { Vec3::new(self.x * s, self.y * s, self.z * s) }
    pub fn dot(self, o: Vec3) -> f64 { self.x * o.x + self.y * o.y + self.z * o.z }
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn norm(self) -> f64 { self.dot(self).sqrt() }
    pub fn normalize(self) -> MathResult<Vec3> {
        let n = self.norm();
        if n < 1e-15 { Err(MathError::new("cannot normalize zero vector")) } else { Ok(self.scale(1.0 / n)) }
    }
    pub fn angle_to(self, o: Vec3) -> MathResult<f64> {
        let d = self.norm() * o.norm();
        if d < 1e-15 { return Err(MathError::new("angle undefined for zero vector")); }
        Ok((self.dot(o) / d).clamp(-1.0, 1.0).acos())
    }
}

/// Signed polygon area (positive for CCW) via the Shoelace formula.
pub fn polygon_area(pts: &[Vec2]) -> f64 {
    if pts.len() < 3 { return 0.0; }
    let mut s = 0.0;
    for i in 0..pts.len() {
        let j = (i + 1) % pts.len();
        s += pts[i].cross(pts[j]);
    }
    0.5 * s
}

/// 2D Convex Hull via Andrew's monotone chain algorithm (CCW order).
pub fn convex_hull(points: &[Vec2]) -> Vec<Vec2> {
    if points.len() <= 2 { return points.to_vec(); }
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap().then(a.y.partial_cmp(&b.y).unwrap()));
    let orient = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut lower: Vec<Vec2> = Vec::new();
    for &p in &pts {
        while lower.len() >= 2 && orient(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }
    let mut upper: Vec<Vec2> = Vec::new();
    for &p in pts.iter().rev() {
        while upper.len() >= 2 && orient(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Ray-sphere intersection returning nearest non-negative distance `t`, if any.
pub fn ray_sphere_intersect(origin: Vec3, dir: Vec3, center: Vec3, radius: f64) -> Option<f64> {
    let oc = origin.sub(center);
    let a = dir.dot(dir);
    let b = 2.0 * oc.dot(dir);
    let c = oc.dot(oc) - radius * radius;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 { return None; }
    let sq = disc.sqrt();
    let t1 = (-b - sq) / (2.0 * a);
    if t1 >= 0.0 { return Some(t1); }
    let t2 = (-b + sq) / (2.0 * a);
    if t2 >= 0.0 { Some(t2) } else { None }
}

/// Projective 4x4 perspective matrix (row-major).
pub fn perspective_4x4(fov_y_rad: f64, aspect: f64, near: f64, far: f64) -> [[f64; 4]; 4] {
    let f = 1.0 / (fov_y_rad * 0.5).tan();
    [
        [f / aspect, 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, (far + near) / (near - far), (2.0 * far * near) / (near - far)],
        [0.0, 0.0, -1.0, 0.0],
    ]
}

/// Hyperbolic distance in the Poincare disk model (|u|, |v| < 1).
pub fn poincare_dist(u: Vec2, v: Vec2) -> MathResult<f64> {
    let u2 = u.dot(u);
    let v2 = v.dot(v);
    if u2 >= 1.0 || v2 >= 1.0 {
        return Err(MathError::new("Poincare disk points must have |p| < 1"));
    }
    let d2 = (u.x - v.x).powi(2) + (u.y - v.y).powi(2);
    let arg = 1.0 + 2.0 * d2 / ((1.0 - u2) * (1.0 - v2));
    Ok(arg.max(1.0).acosh())
}

/// Spherical great-circle distance (radians * radius) via haversine formula.
pub fn spherical_dist(lat1_rad: f64, lon1_rad: f64, lat2_rad: f64, lon2_rad: f64, radius: f64) -> f64 {
    let dlat = lat2_rad - lat1_rad;
    let dlon = lon2_rad - lon1_rad;
    let a = (dlat * 0.5).sin().powi(2) + lat1_rad.cos() * lat2_rad.cos() * (dlon * 0.5).sin().powi(2);
    let c = 2.0 * a.sqrt().min(1.0).asin();
    radius * c
}

/// Differential geometry: curvature κ and torsion τ of parametric 3D curve r(t) at `t`.
pub fn curve_curvature_torsion<F: Fn(f64) -> Vec3>(r: F, t: f64) -> MathResult<(f64, f64)> {
    let h = 1e-3;
    let r_m2 = r(t - 2.0 * h);
    let r_m1 = r(t - h);
    let r_0 = r(t);
    let r_p1 = r(t + h);
    let r_p2 = r(t + 2.0 * h);
    // Central finite differences
    let d1 = r_p1.sub(r_m1).scale(1.0 / (2.0 * h));
    let d2 = r_p1.sub(r_0.scale(2.0)).add(r_m1).scale(1.0 / (h * h));
    let d3 = r_p2.sub(r_p1.scale(2.0)).add(r_m1.scale(2.0)).sub(r_m2).scale(1.0 / (2.0 * h * h * h));
    let cr = d1.cross(d2);
    let d1n = d1.norm();
    let crn = cr.norm();
    if d1n < 1e-12 {
        return Err(MathError::new("degenerate curve speed at parameter t"));
    }
    let kappa = crn / d1n.powi(3);
    let tau = if crn < 1e-12 { 0.0 } else { cr.dot(d3) / (crn * crn) };
    Ok((kappa, tau))
}

/// Simplicial topology: returns (euler_characteristic, betti_0_components) for vertices, edges, faces.
pub fn simplicial_invariants(num_verts: usize, edges: &[(usize, usize)], faces: &[(usize, usize, usize)]) -> (i64, usize) {
    let mut parent: Vec<usize> = (0..num_verts).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for &(u, v) in edges {
        if u < num_verts && v < num_verts {
            let ru = find(&mut parent, u);
            let rv = find(&mut parent, v);
            if ru != rv { parent[ru] = rv; }
        }
    }
    let mut comps = 0usize;
    for i in 0..num_verts {
        if find(&mut parent, i) == i { comps += 1; }
    }
    let euler = num_verts as i64 - edges.len() as i64 + faces.len() as i64;
    (euler, comps)
}
