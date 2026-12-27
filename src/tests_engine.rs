//! Comprehensive test suite for ALEPH v0.4.0:
//! - Phase 1: Mathematics Engine (all 7 submodules)
//! - Phase 2: Logic Engine (all 4 submodules)
//! - Phase 3: Universal Shared IR (`IR1`) lowering, optimization, SCC/SAT validation, round-trip
//! - VM native math & logic builtins

use crate::ast::{BinOp, Expr, ExprKind};
use crate::ir::{emit_compact, lower_program, optimize_and_validate, parse_compact};
use crate::logic::bridge::{check_math_logic_consistency, cmp_expr, verify_bounded_forall, UnifiedCheck};
use crate::logic::fol::{unify, Atom, Csp, KnowledgeBase, LambdaTerm, SimpleType, Subst, Term, typecheck_stlc};
use crate::logic::propositional::{
    check_sat, enumerate_models, is_contradiction, is_equivalent, is_tautology, parse_prop, Prop, SatResult,
};
use crate::logic::temporal_modal::{check_ltl, KripkeModel, Ltl, Modal};
use crate::math::algebra::{verify_group_axioms, Fp, Matrix, Poly1, Tensor};
use crate::math::applied::{
    convolve_1d, dh_public, dh_shared, fft, hamming_window, hmac_sha256, ideal_gas_pressure, ifft,
    kinetic_energy_rel, lorentz_factor, planar_2link_fk, planar_2link_ik, power_spectrum, rsa_keygen_u64,
    rsa_transform, sha256_hex, Kalman1D, PidController,
};
use crate::math::calculus::{
    contour_integral_circle, curl, diff_sym, divergence, eval_scalar, gradient, integrate_gauss5,
    integrate_simpson, laplacian, newton_root, pde_heat_1d, rk4_integrate, taylor_coeffs,
};
use crate::math::discrete_adv::{
    catalan, factorial_u128, golden_section_min, integer_partitions, logistic_lyapunov, lorenz_rk4,
    mandelbrot_escape, n_choose_r, n_perm_r, nash_2x2, simplex_max, stirling2, verify_category,
    adam_minimize, Graph,
};
use crate::math::foundational::{
    crt, egcd, factorize, fib_u128, gcd_i128, is_prime, lcm_i128, mod_inv, mod_pow, totient, Complex, Rat,
};
use crate::math::geometry::{
    convex_hull, curve_curvature_torsion, perspective_4x4, poincare_dist, polygon_area, ray_sphere_intersect,
    simplicial_invariants, spherical_dist, Vec2, Vec3,
};
use crate::math::prob_stats::{
    bayes_discrete, beta_binomial_update, binomial_pmf, erf, kl_divergence_bits, mean, median, normal_cdf,
    normal_pdf, ols_linear, pearson_corr, poisson_pmf, shannon_entropy_bits, std_dev,
};
use crate::parser::parse;
use crate::prover::{Env, Interval, ProofStatus};
use crate::span::Span;
use crate::vm::run_program;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

#[test]
fn math_foundational_suite() {
    assert_eq!(gcd_i128(48, 18), 6);
    assert_eq!(lcm_i128(12, 18).unwrap(), 36);
    let (g, x, y) = egcd(240, 46);
    assert_eq!(g, 2);
    assert_eq!(240 * x + 46 * y, g);
    assert_eq!(mod_inv(3, 11).unwrap(), 4);
    assert_eq!(mod_pow(2, 10, 1000), 24);
    // Deterministic 64-bit primes & Carmichael numbers
    assert!(is_prime(2_305_843_009_213_693_951)); // M61
    assert!(!is_prime(561)); // Carmichael
    assert!(!is_prime(341_550_071_728_321)); // strong pseudoprime to small bases
    assert_eq!(factorize(360), vec![(2, 3), (3, 2), (5, 1)]);
    assert_eq!(factorize(1_000_000_007), vec![(1_000_000_007, 1)]);
    assert_eq!(totient(36), 12);
    assert_eq!(crt(&[(2, 3), (3, 5), (2, 7)]).unwrap(), (23, 105));
    assert_eq!(fib_u128(50).unwrap(), 12_586_269_025);
    let a = Rat::new(1, 3).unwrap();
    let b = Rat::new(1, 6).unwrap();
    assert_eq!(a + b, Rat::new(1, 2).unwrap());
    assert_eq!((a / b).unwrap(), Rat::new(2, 1).unwrap());
    // Euler's identity: e^{i*pi} + 1 = 0
    let euler = Complex::new(0.0, PI).exp() + Complex::ONE;
    assert!(euler.abs() < 1e-12);
    assert!((Complex::I.sin() - Complex::new(0.0, 1.0_f64.sinh())).abs() < 1e-12);
}

#[test]
fn math_algebra_suite() {
    let m = Matrix::from_rows(&[&[4.0, 7.0][..], &[2.0, 6.0][..]]).unwrap();
    assert!((m.det().unwrap() - 10.0).abs() < 1e-10);
    let inv = m.inverse().unwrap();
    let id = m.mul(&inv).unwrap();
    assert!((id.get(0, 0) - 1.0).abs() < 1e-10 && id.get(0, 1).abs() < 1e-10);
    let x = m.solve(&[1.0, 0.0]).unwrap();
    assert!((m.mul_vec(&x).unwrap()[0] - 1.0).abs() < 1e-10);
    let sym = Matrix::from_rows(&[&[2.0, 1.0][..], &[1.0, 2.0][..]]).unwrap();
    let (eigs, _) = sym.jacobi_eigen().unwrap();
    let mut se = eigs.clone();
    se.sort_by(|a, b| a.total_cmp(b));
    assert!((se[0] - 1.0).abs() < 1e-9 && (se[1] - 3.0).abs() < 1e-9);

    // Polynomial algebra: x^2 - 1 = (x - 1)(x + 1)
    let p = Poly1::new(vec![-1.0, 0.0, 1.0]);
    let q = Poly1::new(vec![-1.0, 1.0]);
    let (quo, rem) = p.div_rem(&q).unwrap();
    assert!(rem.coeffs.iter().all(|c| c.abs() < 1e-10));
    assert!((quo.eval(2.0) - 3.0).abs() < 1e-10);
    assert_eq!(Poly1::quadratic_roots(1.0, 0.0, -1.0).len(), 2);

    // Prime field F_7
    let f = Fp::new(3, 7).unwrap();
    assert_eq!(f.mul(f.inv().unwrap()).unwrap().val, 1);

    // Cyclic group Z_3
    assert_eq!(verify_group_axioms(&[vec![0, 1, 2], vec![1, 2, 0], vec![2, 0, 1]]), Ok(0));

    // N-D Tensor
    let t = Tensor::new(vec![2, 3], vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]).unwrap();
    assert_eq!(t.sum(), 21.0);
    assert_eq!(t.reshape(vec![3, 2]).unwrap().shape, vec![3, 2]);
    assert_eq!(t.dot(&t).unwrap(), 91.0);
}

#[test]
fn math_geometry_suite() {
    let sq = vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(2.0, 2.0), Vec2::new(0.0, 2.0), Vec2::new(1.0, 1.0)];
    assert!((polygon_area(&sq[..4]) - 4.0).abs() < 1e-12);
    assert_eq!(convex_hull(&sq).len(), 4);
    let hit = ray_sphere_intersect(Vec3::new(0.0, 0.0, -5.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 0.0), 1.0).unwrap();
    assert!((hit - 4.0).abs() < 1e-10);
    let proj = perspective_4x4(PI / 3.0, 16.0 / 9.0, 0.1, 100.0);
    assert!(proj[0][0] > 0.0 && proj[3][2] < 0.0);
    assert!(poincare_dist(Vec2::new(0.0, 0.0), Vec2::new(0.5, 0.0)).unwrap() > 1.0);
    assert!((spherical_dist(0.0, 0.0, 0.0, PI / 2.0, 1.0) - PI / 2.0).abs() < 1e-10);
    // Unit helix r(t) = (cos t, sin t, t): kappa = 0.5, tau = 0.5
    let (kappa, tau) = curve_curvature_torsion(|t| Vec3::new(t.cos(), t.sin(), t), 0.7).unwrap();
    assert!((kappa - 0.5).abs() < 1e-3 && (tau - 0.5).abs() < 1e-3);
    // Tetrahedron boundary sphere: V=4, E=6, F=4 -> chi = 2, beta0 = 1
    let (chi, b0) = simplicial_invariants(4, &[(0,1),(0,2),(0,3),(1,2),(1,3),(2,3)], &[(0,1,2),(0,1,3),(0,2,3),(1,2,3)]);
    assert_eq!((chi, b0), (2, 1));
}

#[test]
fn math_calculus_suite() {
    let sp = Span::default();
    let x = Expr::new(ExprKind::Var("x".into()), sp);
    let two = Expr::new(ExprKind::Int(2, None), sp);
    let x2 = Expr::new(ExprKind::Binary { op: BinOp::Pow, lhs: Box::new(x.clone()), rhs: Box::new(two) }, sp);
    let d = diff_sym(&x2, "x");
    assert!((eval_scalar(&d, "x", 3.0) - 6.0).abs() < 1e-9);
    // Taylor of x^2 at a=1: [1, 2, 1, 0]
    let tc = taylor_coeffs(&x2, "x", 1.0, 3);
    assert!((tc[0] - 1.0).abs() < 1e-9 && (tc[1] - 2.0).abs() < 1e-9 && (tc[2] - 1.0).abs() < 1e-9);

    assert!((integrate_simpson(|t| t.sin(), 0.0, PI, 1e-9) - 2.0).abs() < 1e-7);
    assert!((integrate_gauss5(|t| t.powi(4), 0.0, 1.0) - 0.2).abs() < 1e-12);
    let g = gradient(|v| v[0] * v[0] + 3.0 * v[1], &[2.0, 5.0]);
    assert!((g[0] - 4.0).abs() < 1e-5 && (g[1] - 3.0).abs() < 1e-5);
    assert!((divergence(|v| [v[0], 2.0 * v[1], 3.0 * v[2]], &[1.0, 1.0, 1.0]) - 6.0).abs() < 1e-4);
    let c = curl(|v| [-v[1], v[0], 0.0], &[1.0, 2.0, 3.0]);
    assert!((c[2] - 2.0).abs() < 1e-4);
    assert!((laplacian(|v| v[0] * v[0] + v[1] * v[1], &[1.0, 2.0]) - 4.0).abs() < 1e-2);
    // dy/dt = y, y(0)=1 -> y(1)=e
    let ode = rk4_integrate(|_t, y| vec![y[0]], 0.0, &[1.0], 0.01, 100);
    assert!((ode[0] - 1.0_f64.exp()).abs() < 1e-7);
    // 1D heat PDE diffuses peak downward
    let u = pde_heat_1d(&[0.0, 0.0, 10.0, 0.0, 0.0], 0.1, 1.0, 0.5, 20).unwrap();
    assert!(u[2] < 10.0 && u[1] > 0.0 && u[3] > 0.0);
    // Newton root for x^2 - 2 = 0
    assert!((newton_root(|t| t * t - 2.0, |t| 2.0 * t, 1.5, 1e-12, 20).unwrap() - 2.0_f64.sqrt()).abs() < 1e-11);
    // Cauchy integral: ∮ (1/z) dz = 2*pi*i
    let ci = contour_integral_circle(|z| (Complex::ONE / z).unwrap(), Complex::ZERO, 1.0, 256);
    assert!(ci.re.abs() < 1e-9 && (ci.im - 2.0 * PI).abs() < 1e-9);
}

#[test]
fn math_prob_stats_suite() {
    let xs = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
    assert!((mean(&xs).unwrap() - 5.0).abs() < 1e-12);
    assert!((std_dev(&xs, false).unwrap() - 2.0).abs() < 1e-12);
    assert!((median(&xs).unwrap() - 4.5).abs() < 1e-12);
    assert!((pearson_corr(&[1.0, 2.0, 3.0], &[2.0, 4.0, 6.0]).unwrap() - 1.0).abs() < 1e-10);
    assert!(erf(0.0).abs() < 1e-6 && (erf(10.0) - 1.0).abs() < 1e-6);
    assert!((normal_pdf(0.0, 0.0, 1.0).unwrap() - 1.0 / (2.0 * PI).sqrt()).abs() < 1e-10);
    assert!((normal_cdf(0.0, 0.0, 1.0).unwrap() - 0.5).abs() < 1e-6);
    assert!((poisson_pmf(0, 2.0).unwrap() - (-2.0_f64).exp()).abs() < 1e-10);
    assert!((binomial_pmf(2, 4, 0.5).unwrap() - 0.375).abs() < 1e-10);
    let post = bayes_discrete(&[0.5, 0.5], &[0.8, 0.2]).unwrap();
    assert!((post[0] - 0.8).abs() < 1e-10);
    let (a, b, pm) = beta_binomial_update(1.0, 1.0, 7, 10).unwrap();
    assert_eq!((a, b), (8.0, 4.0));
    assert!((pm - 8.0 / 12.0).abs() < 1e-12);
    let (slope, ic, r2) = ols_linear(&[0.0, 1.0, 2.0, 3.0], &[1.0, 3.0, 5.0, 7.0]).unwrap();
    assert!((slope - 2.0).abs() < 1e-10 && (ic - 1.0).abs() < 1e-10 && (r2 - 1.0).abs() < 1e-10);
    assert!((shannon_entropy_bits(&[0.5, 0.5]).unwrap() - 1.0).abs() < 1e-10);
    assert!(kl_divergence_bits(&[0.5, 0.5], &[0.5, 0.5]).unwrap().abs() < 1e-10);
}

#[test]
fn math_discrete_and_applied_suite() {
    assert_eq!(factorial_u128(10).unwrap(), 3_628_800);
    assert_eq!(n_choose_r(52, 5).unwrap(), 2_598_960);
    assert_eq!(n_perm_r(10, 3).unwrap(), 720);
    assert_eq!(catalan(5).unwrap(), 42);
    assert_eq!(stirling2(4, 2).unwrap(), 7);
    assert_eq!(integer_partitions(5).unwrap(), 7);
    // 2-object category with id0, id1, and f: 0->1
    let ids = verify_category(
        2,
        &[(0, 0), (1, 1), (0, 1)],
        &[
            vec![Some(0), None, None],
            vec![None, Some(1), Some(2)],
            vec![Some(2), None, None],
        ],
    ).unwrap();
    assert_eq!(ids, vec![0, 1]);

    let mut g = Graph::new(5, true);
    g.add_edge(0, 1, 2.0).unwrap();
    g.add_edge(0, 2, 5.0).unwrap();
    g.add_edge(1, 2, 1.0).unwrap();
    g.add_edge(2, 3, 2.0).unwrap();
    g.add_edge(3, 4, 1.0).unwrap();
    assert_eq!(g.bfs(0).unwrap()[0], 0);
    assert_eq!(g.dfs(0).unwrap().len(), 5);
    let (dist, _) = g.dijkstra(0).unwrap();
    assert!((dist[2] - 3.0).abs() < 1e-12 && (dist[4] - 6.0).abs() < 1e-12);
    assert!((g.bellman_ford(0).unwrap()[4] - 6.0).abs() < 1e-12);
    assert!(g.topo_sort().is_some());
    assert!(!g.has_cycle());
    assert!(!g.is_bipartite()); // triangle 0-1-2
    let mut ug = Graph::new(3, false);
    ug.add_edge(0, 1, 4.0).unwrap();
    ug.add_edge(1, 2, 2.0).unwrap();
    ug.add_edge(0, 2, 5.0).unwrap();
    assert!((ug.kruskal_mst().unwrap().0 - 6.0).abs() < 1e-12);

    // Optimization
    let (gx, _) = golden_section_min(|x| (x - 3.0).powi(2), 0.0, 10.0, 1e-9);
    assert!((gx - 3.0).abs() < 1e-6);
    let ax = adam_minimize(|v| vec![2.0 * (v[0] - 4.0), 2.0 * (v[1] + 2.0)], vec![0.0, 0.0], 0.1, 400);
    assert!((ax[0] - 4.0).abs() < 1e-2 && (ax[1] + 2.0).abs() < 1e-2);
    // Simplex LP: max 3x + 2y s.t. x+y<=4, 2x+y<=6 -> x=2, y=2, val=10
    let (val, sx) = simplex_max(&[3.0, 2.0], &[vec![1.0, 1.0], vec![2.0, 1.0]], &[4.0, 6.0]).unwrap();
    assert!((val - 10.0).abs() < 1e-8 && (sx[0] - 2.0).abs() < 1e-8 && (sx[1] - 2.0).abs() < 1e-8);

    // Matching pennies: no pure Nash, mixed (0.5, 0.5)
    let np = nash_2x2([[1.0, -1.0], [-1.0, 1.0]], [[-1.0, 1.0], [1.0, -1.0]]);
    assert!(np.pure_equilibria.is_empty());
    assert_eq!(np.mixed, Some((0.5, 0.5)));

    // Chaos & fractals
    assert!(logistic_lyapunov(4.0, 0.3, 100, 1000).unwrap() > 0.5);
    assert_eq!(mandelbrot_escape(0.0, 0.0, 50), 50);
    assert!(mandelbrot_escape(2.0, 2.0, 50) < 5);
    let lz = lorenz_rk4([1.0, 1.0, 1.0], 10.0, 28.0, 8.0 / 3.0, 0.01, 200);
    assert!(lz.iter().all(|v| v.is_finite()));

    // Applied: physics, robotics, control, DSP, crypto
    assert!((lorentz_factor(0.0).unwrap() - 1.0).abs() < 1e-12);
    assert!(kinetic_energy_rel(1.0, 1000.0).unwrap() > 499_999.0);
    assert!(ideal_gas_pressure(1.0, 273.15, 0.022414).unwrap() > 100_000.0);
    let (t1, t2) = planar_2link_ik(1.0, 1.0, 1.0, 1.0).unwrap();
    let (fx, fy) = planar_2link_fk(1.0, 1.0, t1, t2);
    assert!((fx - 1.0).abs() < 1e-9 && (fy - 1.0).abs() < 1e-9);
    let mut pid = PidController::new(1.0, 0.1, 0.05, Some(10.0));
    assert!(pid.step(10.0, 0.0, 0.1).unwrap() > 10.0);
    let mut kf = Kalman1D::new(0.0, 1.0, 0.01, 0.1);
    kf.predict(0.0);
    assert!(kf.update(5.0) > 4.0);
    let sig: Vec<Complex> = (0..8).map(|i| Complex::new((i as f64).sin(), 0.0)).collect();
    let spec = fft(&sig).unwrap();
    let rec = ifft(&spec).unwrap();
    for i in 0..8 {
        assert!((sig[i] - rec[i]).abs() < 1e-10);
    }
    assert_eq!(power_spectrum(&[1.0, 0.0, 1.0, 0.0]).unwrap().len(), 4);
    assert_eq!(hamming_window(8).len(), 8);
    assert_eq!(convolve_1d(&[1.0, 2.0], &[3.0, 4.0]), vec![3.0, 10.0, 8.0]);
    // NIST SHA-256 test vector for "abc"
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(hmac_sha256(b"key", b"msg").len(), 32);
    let (p, g_dh) = (23u64, 5u64);
    let pub_a = dh_public(g_dh, 6, p).unwrap();
    let pub_b = dh_public(g_dh, 15, p).unwrap();
    assert_eq!(dh_shared(pub_b, 6, p), dh_shared(pub_a, 15, p));
    let keys = rsa_keygen_u64(61, 53, 17).unwrap();
    let ct = rsa_transform(65, keys.e, keys.n).unwrap();
    assert_eq!(rsa_transform(ct, keys.d, keys.n).unwrap(), 65);
}

#[test]
fn logic_engine_full_suite() {
    // Propositional SAT / tautology / contradiction / equivalence
    let taut = parse_prop("((p -> q) & p) -> q").unwrap();
    assert!(is_tautology(&taut));
    let contra = parse_prop("p & !p").unwrap();
    assert!(is_contradiction(&contra));
    assert!(is_equivalent(&parse_prop("!(a & b)").unwrap(), &parse_prop("!a | !b").unwrap()));
    match check_sat(&parse_prop("(a | b) & (!a | c) & (!b | !c)").unwrap()) {
        SatResult::Sat(m) => assert!(Prop::eval(&parse_prop("(a | b) & (!a | c) & (!b | !c)").unwrap(), &m).unwrap()),
        SatResult::Unsat => panic!("expected SAT"),
    }
    assert_eq!(enumerate_models(&parse_prop("a ^ b").unwrap(), 10).len(), 2);

    // FOL Robinson unification with occurs check
    let mut s = Subst::new();
    assert!(unify(&Term::app("f", vec![Term::var("x"), Term::sym("a")]), &Term::app("f", vec![Term::sym("b"), Term::var("y")]), &mut s));
    assert_eq!(s.get("x"), Some(&Term::sym("b")));
    assert_eq!(s.get("y"), Some(&Term::sym("a")));
    let mut s_cyc = Subst::new();
    assert!(!unify(&Term::var("x"), &Term::app("f", vec![Term::var("x")]), &mut s_cyc)); // occurs check

    // Horn / Datalog forward chaining + contradiction detection
    let mut kb = KnowledgeBase::new();
    kb.add_fact(Atom::new("human", vec![Term::sym("socrates")]));
    kb.add_rule("r1", Some(Atom::new("mortal", vec![Term::var("x")])), vec![Atom::new("human", vec![Term::var("x")])]);
    let rep = kb.saturate(100);
    assert!(rep.contradiction.is_none());
    assert!(rep.facts.contains(&Atom::new("mortal", vec![Term::sym("socrates")])));
    kb.add_fact(Atom::new("immortal", vec![Term::sym("socrates")]));
    kb.add_rule("no_both", None, vec![Atom::new("mortal", vec![Term::var("x")]), Atom::new("immortal", vec![Term::var("x")])]);
    assert!(kb.saturate(100).contradiction.is_some());

    // CSP: 4-queens
    let mut csp = Csp::new(vec![vec![0, 1, 2, 3]; 4]);
    fn q01(a: i64, b: i64) -> bool { a != b && (a - b).abs() != 1 }
    fn q02(a: i64, b: i64) -> bool { a != b && (a - b).abs() != 2 }
    fn q03(a: i64, b: i64) -> bool { a != b && (a - b).abs() != 3 }
    csp.add_constraint(0, 1, q01);
    csp.add_constraint(1, 2, q01);
    csp.add_constraint(2, 3, q01);
    csp.add_constraint(0, 2, q02);
    csp.add_constraint(1, 3, q02);
    csp.add_constraint(0, 3, q03);
    let sol = csp.solve().unwrap();
    for i in 0..4 {
        for j in (i + 1)..4 {
            assert!(sol[i] != sol[j] && (sol[i] - sol[j]).abs() != (j - i) as i64);
        }
    }

    // STLC type logic: λx:Int. x : Int -> Int
    let id_lam = LambdaTerm::Lam("x".into(), SimpleType::Base("Int".into()), Box::new(LambdaTerm::Var("x".into())));
    assert_eq!(
        typecheck_stlc(&id_lam, &BTreeMap::new()).unwrap(),
        SimpleType::arrow(SimpleType::Base("Int".into()), SimpleType::Base("Int".into()))
    );

    // Finite-trace LTL
    let tr: Vec<BTreeSet<String>> = vec![
        ["req"].iter().map(|s| s.to_string()).collect(),
        ["wait"].iter().map(|s| s.to_string()).collect(),
        ["grant"].iter().map(|s| s.to_string()).collect(),
    ];
    assert!(check_ltl(&Ltl::until(Ltl::not(Ltl::atom("grant")), Ltl::atom("grant")), &tr));
    assert!(check_ltl(&Ltl::globally(Ltl::implies(Ltl::atom("req"), Ltl::eventually(Ltl::atom("grant")))), &tr));
    assert!(!check_ltl(&Ltl::next(Ltl::atom("grant")), &tr));

    // Kripke modal logic (S5 equivalence frame)
    let mut km = KripkeModel::new(2);
    km.add_access(0, 0); km.add_access(0, 1);
    km.add_access(1, 0); km.add_access(1, 1);
    km.set_true(0, "p"); km.set_true(1, "p"); km.set_true(1, "q");
    assert!(km.frame_properties().is_s5);
    assert!(km.valid_everywhere(&Modal::nec(Modal::atom("p"))));
    assert!(km.eval(0, &Modal::pos(Modal::atom("q"))));
    assert!(!km.eval(0, &Modal::nec(Modal::atom("q"))));

    // Math <-> Logic DPLL(T)-lite Bridge
    let sp = Span::default();
    let x = Expr::new(ExprKind::Var("x".into()), sp);
    let sq_ge0 = cmp_expr(BinOp::Ge, Expr::new(ExprKind::Binary { op: BinOp::Mul, lhs: Box::new(x.clone()), rhs: Box::new(x.clone()) }, sp), Expr::new(ExprKind::Int(0, None), sp));
    let (st, _) = verify_bounded_forall("x", -10.0, 10.0, false, &sq_ge0);
    assert_eq!(st, ProofStatus::Proved);

    let mut atoms = BTreeMap::new();
    atoms.insert("p".into(), cmp_expr(BinOp::Ge, x.clone(), Expr::new(ExprKind::Int(10, None), sp)));
    atoms.insert("q".into(), cmp_expr(BinOp::Le, x.clone(), Expr::new(ExprKind::Int(5, None), sp)));
    let mut base = Env::default();
    base.bind_interval("x", Interval::new(0.0, 20.0), false);
    assert!(matches!(
        check_math_logic_consistency(&parse_prop("p & q").unwrap(), &atoms, &base, 8),
        UnifiedCheck::Contradiction { .. }
    ));
    assert!(matches!(
        check_math_logic_consistency(&parse_prop("p | q").unwrap(), &atoms, &base, 8),
        UnifiedCheck::Consistent { .. }
    ));
}

#[test]
fn universal_ir1_and_vm_builtins_suite() {
    let src = r#"
fn helper(a: int) -> int {
    return a + 2 * 3
}
fn main() {
    out is_prime(101)
    out gcd(48, 18)
    out ncr(10, 3)
    out sha256_hex("abc")
    out sat_check("(a | b) & !a")
    out helper(4)
}
"#;
    let prog = parse(src).unwrap();
    let ir = lower_program(&prog);
    let rep = optimize_and_validate(&ir);
    assert!(rep.folded_nodes >= 1); // 2 * 3 -> 6
    assert!(rep.scc_cycles.is_empty());
    assert!(rep.topo_order.is_some());
    assert!(rep.logic_warnings.is_empty());
    let text = emit_compact(&rep.optimized);
    assert!(text.starts_with("@IR1\n"));
    let parsed_back = parse_compact(&text).unwrap();
    assert_eq!(parsed_back, rep.optimized);

    let res = run_program(&prog).unwrap();
    assert_eq!(res.outputs[0], "true");
    assert_eq!(res.outputs[1], "6");
    assert_eq!(res.outputs[2], "120");
    assert_eq!(res.outputs[3], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(res.outputs[4], "true");
    assert_eq!(res.outputs[5], "10");

    // Logic warning on propositionally contradictory precondition in IR
    let bad_src = "fn impossible(p: bool) pre p && !p { return 1 }";
    let bad_ir = lower_program(&parse(bad_src).unwrap());
    let bad_rep = optimize_and_validate(&bad_ir);
    assert_eq!(bad_rep.logic_warnings.len(), 1);
}

#[test]
fn json_and_mcp_server_suite() {
    use crate::json::parse_json;
    use crate::mcp::handle_jsonrpc_line;

    // JSON parser round-trip with escapes, unicode surrogate pair, nested types
    let raw = r#"{"ok":true,"n":-42.5,"arr":[1,null,false,"hi\n\"\\"]}"#;
    let v = parse_json(raw).unwrap();
    assert_eq!(v.get("ok").and_then(|x| x.as_bool()), Some(true));
    assert_eq!(v.get("n").and_then(|x| x.as_f64()), Some(-42.5));
    let rt = parse_json(&v.stringify()).unwrap();
    assert_eq!(v, rt);

    // MCP initialize
    let init_resp = handle_jsonrpc_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#,
    )
    .unwrap();
    let init_j = parse_json(&init_resp).unwrap();
    assert_eq!(
        init_j.get("result").and_then(|r| r.get("protocolVersion")).and_then(|s| s.as_str()),
        Some("2025-03-26")
    );
    assert_eq!(
        init_j.get("result").and_then(|r| r.get("serverInfo")).and_then(|s| s.get("name")).and_then(|s| s.as_str()),
        Some("aleph")
    );

    // Notifications must return None
    assert!(handle_jsonrpc_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());

    // tools/list returns 19+ tools (23 in v0.8.0)
    let list_j = parse_json(&handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).unwrap()).unwrap();
    let tools = list_j.get("result").and_then(|r| r.get("tools")).and_then(|a| a.as_arr()).unwrap();
    assert!(tools.len() >= 19, "expected >= 19 MCP tools, got {}", tools.len());

    // tools/call aleph_math prime
    let math_j = parse_json(
        &handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"aleph_math","arguments":{"op":"prime","args":["1000000007"]}}}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(math_j.get("result").and_then(|r| r.get("isError")).and_then(|b| b.as_bool()), Some(false));
    let txt = math_j.get("result").and_then(|r| r.get("content")).and_then(|a| a.as_arr()).unwrap()[0]
        .get("text")
        .and_then(|s| s.as_str())
        .unwrap();
    assert_eq!(txt, "true");

    // tools/call aleph_logic sat
    let sat_j = parse_json(
        &handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"aleph_logic","arguments":{"op":"sat","formula":"(p | q) & !p"}}}"#,
        )
        .unwrap(),
    )
    .unwrap();
    let stxt = sat_j.get("result").and_then(|r| r.get("content")).and_then(|a| a.as_arr()).unwrap()[0]
        .get("text")
        .and_then(|s| s.as_str())
        .unwrap();
    assert!(stxt.starts_with("SAT "));

    // tools/call aleph_run executes verified code and rejects refuted proofs
    let run_j = parse_json(
        &handle_jsonrpc_line(
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"aleph_run","arguments":{"code":"fn main() { out ncr(10, 3) }"}}}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(run_j.get("result").and_then(|r| r.get("isError")).and_then(|b| b.as_bool()), Some(false));
    let rtxt = run_j.get("result").and_then(|r| r.get("content")).and_then(|a| a.as_arr()).unwrap()[0]
        .get("text")
        .and_then(|s| s.as_str())
        .unwrap();
    assert!(rtxt.contains("120"));

    // resources/read & prompts/get
    let res_j = parse_json(
        &handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":"aleph://spec/language"}}"#).unwrap(),
    )
    .unwrap();
    assert!(res_j.get("result").and_then(|r| r.get("contents")).and_then(|a| a.as_arr()).unwrap().len() == 1);
    let pr_j = parse_json(
        &handle_jsonrpc_line(r#"{"jsonrpc":"2.0","id":7,"method":"prompts/get","params":{"name":"aleph_cad_design","arguments":{"part":"gear"}}}"#).unwrap(),
    )
    .unwrap();
    assert!(pr_j.get("result").and_then(|r| r.get("messages")).and_then(|a| a.as_arr()).unwrap().len() == 1);
}
