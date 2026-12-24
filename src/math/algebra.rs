//! Algebra: Dense Linear Algebra (LU det/inv/solve, rank, Jacobi symmetric eigenvalues),
//! Univariate Polynomial Ring (add/sub/mul/div-rem/gcd/deriv/integ/roots),
//! Abstract Algebra (Cyclic groups Z_n axiom verifier, prime fields F_p),
//! and N-Dimensional Tensors.

use crate::math::foundational::{is_prime, mod_inv, mod_pow};
use crate::math::{MathError, MathResult};

#[derive(Debug, Clone, PartialEq)]
pub struct Matrix {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<f64>,
}

impl Matrix {
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Self { rows, cols, data: vec![0.0; rows * cols] }
    }

    pub fn identity(n: usize) -> Self {
        let mut m = Self::zeros(n, n);
        for i in 0..n { m.set(i, i, 1.0); }
        m
    }

    pub fn from_rows(rows: &[&[f64]]) -> MathResult<Self> {
        let r = rows.len();
        let c = rows.first().map(|x| x.len()).unwrap_or(0);
        let mut data = Vec::with_capacity(r * c);
        for row in rows {
            if row.len() != c {
                return Err(MathError::new("ragged matrix rows"));
            }
            data.extend_from_slice(row);
        }
        Ok(Self { rows: r, cols: c, data })
    }

    #[inline]
    pub fn get(&self, r: usize, c: usize) -> f64 { self.data[r * self.cols + c] }
    #[inline]
    pub fn set(&mut self, r: usize, c: usize, v: f64) { self.data[r * self.cols + c] = v; }

    pub fn transpose(&self) -> Self {
        let mut t = Self::zeros(self.cols, self.rows);
        for r in 0..self.rows {
            for c in 0..self.cols {
                t.set(c, r, self.get(r, c));
            }
        }
        t
    }

    pub fn trace(&self) -> MathResult<f64> {
        if self.rows != self.cols {
            return Err(MathError::new("trace requires square matrix"));
        }
        Ok((0..self.rows).map(|i| self.get(i, i)).sum())
    }

    pub fn add(&self, o: &Matrix) -> MathResult<Matrix> {
        if self.rows != o.rows || self.cols != o.cols {
            return Err(MathError::new("matrix add dimension mismatch"));
        }
        Ok(Matrix {
            rows: self.rows,
            cols: self.cols,
            data: self.data.iter().zip(&o.data).map(|(a, b)| a + b).collect(),
        })
    }

    pub fn mul(&self, o: &Matrix) -> MathResult<Matrix> {
        if self.cols != o.rows {
            return Err(MathError::new("matrix mul dimension mismatch"));
        }
        let mut out = Matrix::zeros(self.rows, o.cols);
        for r in 0..self.rows {
            for k in 0..self.cols {
                let a = self.get(r, k);
                for c in 0..o.cols {
                    out.data[r * o.cols + c] += a * o.data[k * o.cols + c];
                }
            }
        }
        Ok(out)
    }

    pub fn mul_vec(&self, v: &[f64]) -> MathResult<Vec<f64>> {
        if self.cols != v.len() {
            return Err(MathError::new("matrix-vector dimension mismatch"));
        }
        let mut out = vec![0.0; self.rows];
        for r in 0..self.rows {
            let mut s = 0.0;
            for c in 0..self.cols {
                s += self.get(r, c) * v[c];
            }
            out[r] = s;
        }
        Ok(out)
    }

    /// Determinant via Gaussian elimination with partial pivoting.
    pub fn det(&self) -> MathResult<f64> {
        if self.rows != self.cols {
            return Err(MathError::new("det requires square matrix"));
        }
        let n = self.rows;
        let mut a = self.clone();
        let mut sign = 1.0;
        for i in 0..n {
            let mut piv = i;
            let mut best = a.get(i, i).abs();
            for r in (i + 1)..n {
                let v = a.get(r, i).abs();
                if v > best { best = v; piv = r; }
            }
            if best < 1e-14 {
                return Ok(0.0);
            }
            if piv != i {
                sign = -sign;
                for c in 0..n {
                    let tmp = a.get(i, c);
                    let pv = a.get(piv, c);
                    a.set(i, c, pv);
                    a.set(piv, c, tmp);
                }
            }
            let d = a.get(i, i);
            for r in (i + 1)..n {
                let f = a.get(r, i) / d;
                for c in i..n {
                    let v = a.get(r, c) - f * a.get(i, c);
                    a.set(r, c, v);
                }
            }
        }
        let mut prod = sign;
        for i in 0..n { prod *= a.get(i, i); }
        Ok(prod)
    }

    /// Solve linear system A * x = b via Gaussian elimination with partial pivoting.
    pub fn solve(&self, b: &[f64]) -> MathResult<Vec<f64>> {
        let n = self.rows;
        if self.cols != n || b.len() != n {
            return Err(MathError::new("solve requires square A and matching b"));
        }
        let mut aug = Matrix::zeros(n, n + 1);
        for r in 0..n {
            for c in 0..n { aug.set(r, c, self.get(r, c)); }
            aug.set(r, n, b[r]);
        }
        for i in 0..n {
            let mut piv = i;
            let mut best = aug.get(i, i).abs();
            for r in (i + 1)..n {
                let v = aug.get(r, i).abs();
                if v > best { best = v; piv = r; }
            }
            if best < 1e-14 {
                return Err(MathError::new("singular matrix in solve"));
            }
            if piv != i {
                for c in i..=n {
                    let t = aug.get(i, c);
                    let pv = aug.get(piv, c);
                    aug.set(i, c, pv);
                    aug.set(piv, c, t);
                }
            }
            let d = aug.get(i, i);
            for r in (i + 1)..n {
                let f = aug.get(r, i) / d;
                for c in i..=n {
                    let v = aug.get(r, c) - f * aug.get(i, c);
                    aug.set(r, c, v);
                }
            }
        }
        let mut x = vec![0.0; n];
        for i in (0..n).rev() {
            let mut s = aug.get(i, n);
            for c in (i + 1)..n { s -= aug.get(i, c) * x[c]; }
            x[i] = s / aug.get(i, i);
        }
        Ok(x)
    }

    /// Matrix inverse via Gauss-Jordan elimination with partial pivoting.
    pub fn inverse(&self) -> MathResult<Matrix> {
        let n = self.rows;
        if self.cols != n {
            return Err(MathError::new("inverse requires square matrix"));
        }
        let mut aug = Matrix::zeros(n, 2 * n);
        for r in 0..n {
            for c in 0..n { aug.set(r, c, self.get(r, c)); }
            aug.set(r, n + r, 1.0);
        }
        for i in 0..n {
            let mut piv = i;
            let mut best = aug.get(i, i).abs();
            for r in (i + 1)..n {
                let v = aug.get(r, i).abs();
                if v > best { best = v; piv = r; }
            }
            if best < 1e-14 {
                return Err(MathError::new("singular matrix cannot be inverted"));
            }
            if piv != i {
                for c in 0..(2 * n) {
                    let t = aug.get(i, c);
                    let pv = aug.get(piv, c);
                    aug.set(i, c, pv);
                    aug.set(piv, c, t);
                }
            }
            let d = aug.get(i, i);
            for c in 0..(2 * n) {
                let v = aug.get(i, c) / d;
                aug.set(i, c, v);
            }
            for r in 0..n {
                if r == i { continue; }
                let f = aug.get(r, i);
                for c in 0..(2 * n) {
                    let v = aug.get(r, c) - f * aug.get(i, c);
                    aug.set(r, c, v);
                }
            }
        }
        let mut inv = Matrix::zeros(n, n);
        for r in 0..n {
            for c in 0..n { inv.set(r, c, aug.get(r, n + c)); }
        }
        Ok(inv)
    }

    pub fn rank(&self) -> usize {
        let mut a = self.clone();
        let mut r = 0usize;
        for c in 0..a.cols {
            if r >= a.rows { break; }
            let mut piv = r;
            let mut best = a.get(r, c).abs();
            for i in (r + 1)..a.rows {
                let v = a.get(i, c).abs();
                if v > best { best = v; piv = i; }
            }
            if best < 1e-11 { continue; }
            if piv != r {
                for j in c..a.cols {
                    let t = a.get(r, j);
                    let pv = a.get(piv, j);
                    a.set(r, j, pv);
                    a.set(piv, j, t);
                }
            }
            let d = a.get(r, c);
            for i in (r + 1)..a.rows {
                let f = a.get(i, c) / d;
                for j in c..a.cols {
                    let v = a.get(i, j) - f * a.get(r, j);
                    a.set(i, j, v);
                }
            }
            r += 1;
        }
        r
    }

    /// Jacobi eigenvalue algorithm for real symmetric matrices.
    /// Returns (sorted_eigenvalues, eigenvector_matrix_columns).
    pub fn jacobi_eigen(&self) -> MathResult<(Vec<f64>, Matrix)> {
        let n = self.rows;
        if self.cols != n {
            return Err(MathError::new("eigen requires square matrix"));
        }
        let mut a = self.clone();
        let mut v = Matrix::identity(n);
        for _ in 0..(n * n * 30 + 50) {
            let (mut p, mut q, mut max_off) = (0usize, 1usize, 0.0f64);
            for i in 0..n {
                for j in (i + 1)..n {
                    let val = a.get(i, j).abs();
                    if val > max_off { max_off = val; p = i; q = j; }
                }
            }
            if max_off < 1e-12 { break; }
            let app = a.get(p, p);
            let aqq = a.get(q, q);
            let apq = a.get(p, q);
            let phi = 0.5 * (2.0 * apq).atan2(aqq - app);
            let (s, c) = phi.sin_cos();
            for i in 0..n {
                if i != p && i != q {
                    let aip = a.get(i, p);
                    let aiq = a.get(i, q);
                    a.set(i, p, c * aip - s * aiq);
                    a.set(p, i, a.get(i, p));
                    a.set(i, q, s * aip + c * aiq);
                    a.set(q, i, a.get(i, q));
                }
            }
            a.set(p, p, c * c * app - 2.0 * s * c * apq + s * s * aqq);
            a.set(q, q, s * s * app + 2.0 * s * c * apq + c * c * aqq);
            a.set(p, q, 0.0);
            a.set(q, p, 0.0);
            for i in 0..n {
                let vip = v.get(i, p);
                let viq = v.get(i, q);
                v.set(i, p, c * vip - s * viq);
                v.set(i, q, s * vip + c * viq);
            }
        }
        let mut pairs: Vec<(f64, usize)> = (0..n).map(|i| (a.get(i, i), i)).collect();
        pairs.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap_or(std::cmp::Ordering::Equal));
        let evals = pairs.iter().map(|(e, _)| *e).collect();
        let mut vecs = Matrix::zeros(n, n);
        for (col, (_, src_col)) in pairs.iter().enumerate() {
            for r in 0..n { vecs.set(r, col, v.get(r, *src_col)); }
        }
        Ok((evals, vecs))
    }
}

/// Univariate real polynomial c[0] + c[1]*x + ... + c[d]*x^d.
#[derive(Debug, Clone, PartialEq)]
pub struct Poly1 {
    pub coeffs: Vec<f64>,
}

impl Poly1 {
    pub fn new(mut coeffs: Vec<f64>) -> Self {
        while coeffs.len() > 1 && coeffs.last().map(|x| x.abs() < 1e-13).unwrap_or(false) {
            coeffs.pop();
        }
        if coeffs.is_empty() { coeffs.push(0.0); }
        Self { coeffs }
    }

    pub fn degree(&self) -> usize {
        if self.coeffs.len() == 1 && self.coeffs[0].abs() < 1e-13 { 0 } else { self.coeffs.len() - 1 }
    }

    pub fn eval(&self, x: f64) -> f64 {
        let mut acc = 0.0;
        for &c in self.coeffs.iter().rev() { acc = acc * x + c; }
        acc
    }

    pub fn add(&self, o: &Poly1) -> Poly1 {
        let n = self.coeffs.len().max(o.coeffs.len());
        let mut c = vec![0.0; n];
        for (i, v) in self.coeffs.iter().enumerate() { c[i] += v; }
        for (i, v) in o.coeffs.iter().enumerate() { c[i] += v; }
        Poly1::new(c)
    }

    pub fn mul(&self, o: &Poly1) -> Poly1 {
        let mut c = vec![0.0; self.coeffs.len() + o.coeffs.len() - 1];
        for (i, a) in self.coeffs.iter().enumerate() {
            for (j, b) in o.coeffs.iter().enumerate() {
                c[i + j] += a * b;
            }
        }
        Poly1::new(c)
    }

    pub fn deriv(&self) -> Poly1 {
        if self.coeffs.len() <= 1 { return Poly1::new(vec![0.0]); }
        Poly1::new((1..self.coeffs.len()).map(|i| self.coeffs[i] * i as f64).collect())
    }

    pub fn integrate(&self, c0: f64) -> Poly1 {
        let mut c = Vec::with_capacity(self.coeffs.len() + 1);
        c.push(c0);
        for (i, v) in self.coeffs.iter().enumerate() {
            c.push(v / (i as f64 + 1.0));
        }
        Poly1::new(c)
    }

    pub fn div_rem(&self, d: &Poly1) -> MathResult<(Poly1, Poly1)> {
        if d.coeffs.len() == 1 && d.coeffs[0].abs() < 1e-13 {
            return Err(MathError::new("polynomial division by zero"));
        }
        let mut rem = self.coeffs.clone();
        let ddeg = d.degree();
        let lead = d.coeffs[ddeg];
        if rem.len() <= ddeg {
            return Ok((Poly1::new(vec![0.0]), Poly1::new(rem)));
        }
        let mut q = vec![0.0; rem.len() - ddeg];
        for i in (ddeg..rem.len()).rev() {
            let coef = rem[i] / lead;
            q[i - ddeg] = coef;
            for j in 0..=ddeg {
                rem[i - ddeg + j] -= coef * d.coeffs[j];
            }
        }
        Ok((Poly1::new(q), Poly1::new(rem)))
    }

    pub fn gcd(&self, o: &Poly1) -> Poly1 {
        let mut a = self.clone();
        let mut b = o.clone();
        while b.coeffs.len() > 1 || b.coeffs[0].abs() > 1e-11 {
            match a.div_rem(&b) {
                Ok((_, r)) => { a = b; b = r; }
                Err(_) => break,
            }
        }
        let lead = *a.coeffs.last().unwrap_or(&1.0);
        if lead.abs() > 1e-12 {
            a.coeffs.iter_mut().for_each(|c| *c /= lead);
        }
        a
    }

    /// Solve quadratic a*x^2 + b*x + c == 0 over reals.
    pub fn quadratic_roots(a: f64, b: f64, c: f64) -> Vec<f64> {
        if a.abs() < 1e-14 {
            return if b.abs() < 1e-14 { Vec::new() } else { vec![-c / b] };
        }
        let disc = b * b - 4.0 * a * c;
        if disc < -1e-12 {
            Vec::new()
        } else if disc.abs() <= 1e-12 {
            vec![-b / (2.0 * a)]
        } else {
            let sd = disc.sqrt();
            let mut r = vec![(-b - sd) / (2.0 * a), (-b + sd) / (2.0 * a)];
            r.sort_by(|x, y| x.partial_cmp(y).unwrap());
            r
        }
    }
}

/// Finite prime field F_p element arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fp {
    pub val: u64,
    pub p: u64,
}

impl Fp {
    pub fn new(val: i128, p: u64) -> MathResult<Self> {
        if !is_prime(p) {
            return Err(MathError::new(format!("{} is not prime for F_p", p)));
        }
        Ok(Self { val: val.rem_euclid(p as i128) as u64, p })
    }
    pub fn add(self, o: Fp) -> MathResult<Fp> {
        if self.p != o.p { return Err(MathError::new("mismatched field characteristic")); }
        Ok(Fp { val: (self.val + o.val) % self.p, p: self.p })
    }
    pub fn mul(self, o: Fp) -> MathResult<Fp> {
        if self.p != o.p { return Err(MathError::new("mismatched field characteristic")); }
        Ok(Fp { val: ((self.val as u128 * o.val as u128) % self.p as u128) as u64, p: self.p })
    }
    pub fn inv(self) -> MathResult<Fp> {
        let inv = mod_inv(self.val as i128, self.p as i128)?;
        Ok(Fp { val: inv as u64, p: self.p })
    }
    pub fn pow(self, exp: u64) -> Fp {
        Fp { val: mod_pow(self.val, exp, self.p), p: self.p }
    }
}

/// Verify finite group axioms (closure, identity, inverses, associativity) on a Cayley table.
pub fn verify_group_axioms(table: &[Vec<usize>]) -> Result<usize, String> {
    let n = table.len();
    if n == 0 || table.iter().any(|row| row.len() != n) {
        return Err("non-square or empty Cayley table".into());
    }
    for row in table {
        if row.iter().any(|&v| v >= n) {
            return Err("closure violated".into());
        }
    }
    let id = (0..n)
        .find(|&e| (0..n).all(|x| table[e][x] == x && table[x][e] == x))
        .ok_or_else(|| "no identity element".to_string())?;
    for x in 0..n {
        if !(0..n).any(|y| table[x][y] == id && table[y][x] == id) {
            return Err(format!("element {} has no inverse", x));
        }
    }
    for a in 0..n {
        for b in 0..n {
            for c in 0..n {
                if table[table[a][b]][c] != table[a][table[b][c]] {
                    return Err("associativity violated".into());
                }
            }
        }
    }
    Ok(id)
}

/// N-Dimensional dense Tensor with elementwise ops, reshape, sum, and matmul/dot.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f64>,
}

impl Tensor {
    pub fn new(shape: Vec<usize>, data: Vec<f64>) -> MathResult<Self> {
        let expected: usize = shape.iter().product();
        if expected != data.len() {
            return Err(MathError::new(format!("tensor shape {:?} expects {} elems, got {}", shape, expected, data.len())));
        }
        Ok(Self { shape, data })
    }

    pub fn reshape(&self, new_shape: Vec<usize>) -> MathResult<Self> {
        Self::new(new_shape, self.data.clone())
    }

    pub fn add(&self, o: &Tensor) -> MathResult<Tensor> {
        if self.shape != o.shape {
            return Err(MathError::new("tensor shape mismatch in add"));
        }
        Ok(Tensor { shape: self.shape.clone(), data: self.data.iter().zip(&o.data).map(|(a, b)| a + b).collect() })
    }

    pub fn hadamard(&self, o: &Tensor) -> MathResult<Tensor> {
        if self.shape != o.shape {
            return Err(MathError::new("tensor shape mismatch in hadamard"));
        }
        Ok(Tensor { shape: self.shape.clone(), data: self.data.iter().zip(&o.data).map(|(a, b)| a * b).collect() })
    }

    pub fn sum(&self) -> f64 {
        self.data.iter().sum()
    }

    pub fn dot(&self, o: &Tensor) -> MathResult<f64> {
        if self.data.len() != o.data.len() {
            return Err(MathError::new("tensor dot length mismatch"));
        }
        Ok(self.data.iter().zip(&o.data).map(|(a, b)| a * b).sum())
    }
}
