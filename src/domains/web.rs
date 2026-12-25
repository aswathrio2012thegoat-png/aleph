use crate::ast::*;
use crate::domains::{get_arg_num, get_arg_str, html_escape, is_safe_ident, js_str};
use crate::printer::format_expr_str;
use crate::types::VerificationReport;
use std::collections::{HashMap, HashSet};

/// Compile an `app` or `web` domain declaration into a single zero-dependency HTML/CSS/JS bundle.
pub fn build_web_html(d: &DomainDecl, report: &VerificationReport) -> String {
    build_web_html_with_fns(d, report, &[])
}

/// Same as `build_web_html`, also emitting JS translations of top-level helper `fn`s called by actions.
pub fn build_web_html_with_fns(d: &DomainDecl, report: &VerificationReport, all_fns: &[FnDecl]) -> String {
    let mut state_decls = Vec::new();
    let mut invariants = Vec::new();
    let mut actions = Vec::new();
    let mut ui_children: Vec<DomainEntry> = Vec::new();

    for e in &d.entries {
        match e {
            DomainEntry::State { name, init, .. } => {
                if is_safe_ident(name) {
                    state_decls.push((name.clone(), expr_to_js(init)));
                }
            }
            DomainEntry::Invariant { cond, .. } => {
                invariants.push((format_expr_str(cond), expr_to_js(cond)));
            }
            DomainEntry::Action { name, params, body, .. } => {
                if is_safe_ident(name) {
                    actions.push((name.clone(), params.clone(), body.clone()));
                }
            }
            DomainEntry::Node { name, children, .. } if name == "ui" || name == "view" || name == "page" => {
                ui_children.extend(children.clone());
            }
            other @ DomainEntry::Node { .. } => ui_children.push(other.clone()),
            _ => {}
        }
    }

    let state_names: Vec<String> = state_decls.iter().map(|(n, _)| n.clone()).collect();
    let action_names: HashSet<String> = actions.iter().map(|(n, _, _)| n.clone()).collect();
    let mut html_body = String::new();
    let mut bindings = Vec::new();
    for node in &ui_children {
        render_ui_node(node, &state_names, &action_names, &mut html_body, &mut bindings);
    }

    let mut js_state = String::from("const S = {\n");
    for (n, init) in &state_decls {
        js_state.push_str(&format!("  {}: {},\n", n, init));
    }
    js_state.push_str("};\n");

    // Collect and emit top-level helper `fn`s transitively referenced by actions/UI
    let fn_map: HashMap<&str, &FnDecl> = all_fns.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut needed: Vec<String> = Vec::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = Vec::new();
    for (_, _, body) in &actions {
        collect_block_calls(body, &mut stack);
    }
    for e in &ui_children {
        collect_entry_calls(e, &mut stack);
    }
    while let Some(cname) = stack.pop() {
        if visited.contains(&cname) || action_names.contains(&cname) {
            continue;
        }
        if let Some(f) = fn_map.get(cname.as_str()) {
            if is_safe_ident(&f.name) {
                visited.insert(cname.clone());
                needed.push(cname);
                collect_block_calls(&f.body, &mut stack);
            }
        }
    }
    let mut js_helpers = String::new();
    for hname in &needed {
        if let Some(f) = fn_map.get(hname.as_str()) {
            let plist = f
                .params
                .iter()
                .filter(|p| is_safe_ident(&p.name))
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            js_helpers.push_str(&format!("function {}({}) {{\n", f.name, plist));
            let local_none: &[String] = &[];
            for s in &f.body.stmts {
                js_helpers.push_str(&format!("  {}\n", stmt_to_js(s, local_none)));
            }
            if let Some(t) = &f.body.tail {
                js_helpers.push_str(&format!("  return {};\n", expr_to_js(t)));
            }
            js_helpers.push_str("}\n");
        }
    }

    let mut js_actions = String::new();
    for (aname, params, body) in &actions {
        let plist = params
            .iter()
            .filter(|p| is_safe_ident(&p.name))
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        js_actions.push_str(&format!("function {}({}) {{\n", aname, plist));
        for s in &body.stmts {
            js_actions.push_str(&format!("  {}\n", stmt_to_js(s, &state_names)));
        }
        js_actions.push_str("  render();\n}\n");
    }

    let mut js_invs = String::from("function checkInvariants() {\n  const fails = [];\n");
    for (raw, js) in &invariants {
        let scoped = scope_state_refs(js, &state_names);
        js_invs.push_str(&format!(
            "  if (!({})) fails.push({});\n",
            scoped,
            js_str(raw)
        ));
    }
    js_invs.push_str("  const badge = document.getElementById('aleph-proof-badge');\n");
    js_invs.push_str("  if (badge) { badge.textContent = fails.length ? 'INV VIOLATED: ' + fails.join(', ') : 'PROVED · ' + PROVED_COUNT + ' obligations'; badge.dataset.ok = fails.length ? '0' : '1'; }\n}\n");

    let mut js_render = String::from("function render() {\n");
    for b in &bindings {
        js_render.push_str(&format!("  {}\n", b));
    }
    js_render.push_str("  checkInvariants();\n}\n");

    format!(
r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<style>
  :root {{
    --bg: #070b14; --surface: #111827; --surface2: #1a2335;
    --border: rgba(148,163,184,.18); --text: #f1f5f9; --muted: #94a3b8;
    --accent: #38bdf8; --accent2: #818cf8; --ok: #34d399; --err: #fb7185;
  }}
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: ui-sans-serif, system-ui, -apple-system, sans-serif;
    background: radial-gradient(circle at 20% 0%, #172554 0%, var(--bg) 52%);
    color: var(--text); min-height: 100vh; padding: 2rem; line-height: 1.5;
  }}
  .shell {{ max-width: 980px; margin: 0 auto; display: flex; flex-direction: column; gap: 1.25rem; }}
  .topbar {{ display: flex; justify-content: space-between; align-items: center; flex-wrap: wrap; gap: .75rem; }}
  .brand {{ font-size: .85rem; letter-spacing: .16em; text-transform: uppercase; color: var(--accent); font-weight: 700; }}
  #aleph-proof-badge {{
    font-size: .75rem; padding: .35rem .75rem; border-radius: 999px; font-weight: 600;
    background: rgba(52,211,153,.14); color: var(--ok); border: 1px solid rgba(52,211,153,.35);
  }}
  #aleph-proof-badge[data-ok="0"] {{ background: rgba(251,113,133,.15); color: var(--err); border-color: rgba(251,113,133,.4); }}
  .hero {{
    padding: 2rem; border-radius: 20px; border: 1px solid var(--border);
    background: linear-gradient(135deg, rgba(56,189,248,.12), rgba(129,140,248,.08) 60%, rgba(17,24,39,.9));
  }}
  .hero h1 {{ font-size: clamp(1.7rem, 3vw, 2.4rem); letter-spacing: -.02em; margin-bottom: .4rem; }}
  .hero p {{ color: var(--muted); font-size: 1rem; }}
  .card {{
    background: rgba(17,24,39,.88); border: 1px solid var(--border); border-radius: 16px;
    padding: 1.4rem; display: flex; flex-direction: column; gap: 1rem;
    box-shadow: 0 18px 40px -24px rgba(0,0,0,.7);
  }}
  .card h2 {{ font-size: 1.05rem; color: var(--text); font-weight: 600; }}
  .grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 1rem; }}
  .row {{ display: flex; flex-wrap: wrap; gap: .75rem; align-items: center; }}
  .col {{ display: flex; flex-direction: column; gap: .75rem; }}
  .stat {{
    background: var(--surface2); border: 1px solid var(--border); border-radius: 12px; padding: 1rem;
  }}
  .stat-label {{ font-size: .78rem; color: var(--muted); text-transform: uppercase; letter-spacing: .06em; }}
  .stat-val {{ font-size: 1.9rem; font-weight: 700; color: var(--accent); margin-top: .2rem; font-variant-numeric: tabular-nums; }}
  button {{
    background: linear-gradient(135deg, var(--accent), var(--accent2)); color: #06101f;
    border: none; padding: .65rem 1.15rem; border-radius: 10px; font-weight: 700;
    cursor: pointer; transition: transform .12s, filter .12s; font-size: .92rem;
  }}
  button:hover {{ filter: brightness(1.1); transform: translateY(-1px); }}
  button:active {{ transform: translateY(0); }}
  label.ctrl {{ display: flex; flex-direction: column; gap: .35rem; font-size: .88rem; color: var(--muted); }}
  input[type=range] {{ accent-color: var(--accent); width: 100%; }}
  input[type=text], input[type=number] {{
    background: var(--surface2); border: 1px solid var(--border); color: var(--text);
    padding: .55rem .8rem; border-radius: 8px; font-size: .95rem;
  }}
  .badge {{
    display: inline-block; padding: .22rem .6rem; border-radius: 999px; font-size: .76rem;
    background: rgba(56,189,248,.16); color: var(--accent); border: 1px solid rgba(56,189,248,.3);
  }}
  .bar-wrap {{ display: flex; flex-direction: column; gap: .4rem; }}
  .bar-track {{ height: 10px; background: var(--surface2); border-radius: 999px; overflow: hidden; }}
  .bar-fill {{ height: 100%; background: linear-gradient(90deg, var(--accent), var(--accent2)); transition: width .2s; }}
  footer {{ color: var(--muted); font-size: .78rem; text-align: center; margin-top: 1rem; }}
</style>
</head>
<body>
<div class="shell">
  <div class="topbar">
    <div class="brand">ALEPH · {kind_upper}</div>
    <div id="aleph-proof-badge" data-ok="1">PROVED</div>
  </div>
  {body}
  <footer>Compiled by Aleph (zero external dependencies) · single self-contained file</footer>
</div>
<script>
const PROVED_COUNT = {proved_count};
{js_state}
{js_helpers}
{js_actions}
{js_invs}
{js_render}
render();
</script>
</body>
</html>
"#,
        title = html_escape(&d.name),
        kind_upper = d.kind.as_str().to_uppercase(),
        body = html_body,
        proved_count = report.proved_count(),
        js_state = js_state,
        js_helpers = js_helpers,
        js_actions = js_actions,
        js_invs = js_invs,
        js_render = js_render,
    )
}

fn render_ui_node(
    entry: &DomainEntry,
    state_names: &[String],
    action_names: &HashSet<String>,
    out: &mut String,
    bindings: &mut Vec<String>,
) {
    let DomainEntry::Node { name, label, args, children, .. } = entry else { return };
    match name.as_str() {
        "hero" => {
            let t = get_arg_str(args, "title", 0).or_else(|| label.clone()).unwrap_or_default();
            let s = get_arg_str(args, "subtitle", 1).unwrap_or_default();
            out.push_str(&format!(
                "<section class=\"hero\"><h1>{}</h1><p>{}</p></section>\n",
                html_escape(&t),
                html_escape(&s)
            ));
        }
        "card" | "panel" | "section" => {
            out.push_str("<div class=\"card\">");
            if let Some(t) = get_arg_str(args, "title", 0).or_else(|| label.clone()) {
                out.push_str(&format!("<h2>{}</h2>", html_escape(&t)));
            }
            for c in children {
                render_ui_node(c, state_names, action_names, out, bindings);
            }
            out.push_str("</div>\n");
        }
        "row" | "col" | "grid" | "nav" => {
            out.push_str(&format!("<div class=\"{}\">", name));
            for c in children {
                render_ui_node(c, state_names, action_names, out, bindings);
            }
            out.push_str("</div>\n");
        }
        "text" | "p" => {
            let v = get_arg_str(args, "value", 0).or_else(|| label.clone()).unwrap_or_default();
            out.push_str(&format!("<p>{}</p>\n", html_escape(&v)));
        }
        "badge" => {
            let v = get_arg_str(args, "label", 0).or_else(|| label.clone()).unwrap_or_default();
            out.push_str(&format!("<span class=\"badge\">{}</span>\n", html_escape(&v)));
        }
        "stat" => {
            let id = format!("st_{}", bindings.len());
            let lbl = get_arg_str(args, "label", 0).unwrap_or_default();
            let unit = get_arg_str(args, "unit", 2).unwrap_or_default();
            let expr = args
                .iter()
                .find(|a| a.key.as_deref() == Some("value"))
                .map(|a| scope_state_refs(&expr_to_js(&a.value), state_names))
                .unwrap_or_else(|| "0".into());
            out.push_str(&format!(
                "<div class=\"stat\"><div class=\"stat-label\">{}</div><div class=\"stat-val\" id=\"{}\">—</div></div>\n",
                html_escape(&lbl), id
            ));
            let unit_prefix = if unit == "$" { format!("{} + ", js_str("$")) } else { String::new() };
            let unit_suffix = if unit != "$" && !unit.is_empty() {
                format!(" + {}", js_str(&format!(" {}", unit)))
            } else {
                String::new()
            };
            bindings.push(format!(
                "document.getElementById('{id}').textContent = {unit_prefix}Number({expr}).toLocaleString(undefined, {{maximumFractionDigits:2}}){unit_suffix};",
                id = id,
                expr = expr,
                unit_prefix = unit_prefix,
                unit_suffix = unit_suffix
            ));
        }
        "btn" | "button" => {
            let lbl = get_arg_str(args, "label", 0).or_else(|| label.clone()).unwrap_or_else(|| "Run".into());
            // Restrict on_click strictly to calls targeting declared action names!
            let safe_onclick = args
                .iter()
                .find(|a| a.key.as_deref() == Some("on_click"))
                .and_then(|a| safe_action_call(&a.value, action_names))
                .unwrap_or_default();
            if safe_onclick.is_empty() {
                out.push_str(&format!("<button disabled title=\"undeclared action\">{}</button>\n", html_escape(&lbl)));
            } else {
                out.push_str(&format!(
                    "<button onclick=\"{}\">{}</button>\n",
                    html_escape(&safe_onclick),
                    html_escape(&lbl)
                ));
            }
        }
        "slider" => {
            let id = format!("sl_{}", bindings.len());
            let lbl = get_arg_str(args, "label", 0).unwrap_or_else(|| "Value".into());
            let bind = get_arg_str(args, "bind", 1).unwrap_or_default();
            let min = get_arg_num(args, "min", 2).unwrap_or(0.0);
            let max = get_arg_num(args, "max", 3).unwrap_or(100.0);
            // Only bind sliders to declared, safe state identifiers!
            if !is_safe_ident(&bind) || !state_names.contains(&bind) {
                out.push_str(&format!(
                    "<label class=\"ctrl\"><span>{} (unbound state)</span><input id=\"{id}\" type=\"range\" min=\"{min}\" max=\"{max}\" disabled></label>\n",
                    html_escape(&lbl), id = id, min = min, max = max
                ));
            } else {
                out.push_str(&format!(
                    "<label class=\"ctrl\"><span>{} (<strong id=\"{id}_v\"></strong>)</span><input id=\"{id}\" type=\"range\" min=\"{min}\" max=\"{max}\" oninput=\"S.{bind}=Number(this.value);render()\"></label>\n",
                    html_escape(&lbl), id = id, min = min, max = max, bind = bind
                ));
                bindings.push(format!(
                    "document.getElementById('{id}').value = S.{bind}; document.getElementById('{id}_v').textContent = Math.round(S.{bind}*100)/100;",
                    id = id, bind = bind
                ));
            }
        }
        "progress" | "bar" => {
            let id = format!("pb_{}", bindings.len());
            let lbl = get_arg_str(args, "label", 0).unwrap_or_default();
            let max = get_arg_num(args, "max", 2).unwrap_or(100.0);
            let expr = args
                .iter()
                .find(|a| a.key.as_deref() == Some("value"))
                .map(|a| scope_state_refs(&expr_to_js(&a.value), state_names))
                .unwrap_or_else(|| "0".into());
            out.push_str(&format!(
                "<div class=\"bar-wrap\"><span class=\"stat-label\">{}</span><div class=\"bar-track\"><div class=\"bar-fill\" id=\"{id}\"></div></div></div>\n",
                html_escape(&lbl), id = id
            ));
            bindings.push(format!(
                "document.getElementById('{id}').style.width = Math.max(0, Math.min(100, ({expr})/{max}*100)) + '%';",
                id = id, expr = expr, max = max.max(1e-6)
            ));
        }
        _ => {
            out.push_str(&format!("<div class=\"card\"><strong>{}</strong>", html_escape(name)));
            for c in children {
                render_ui_node(c, state_names, action_names, out, bindings);
            }
            out.push_str("</div>\n");
        }
    }
}

fn safe_action_call(e: &Expr, action_names: &HashSet<String>) -> Option<String> {
    match &e.kind {
        ExprKind::NamedCall { name, args } if is_safe_ident(name) && action_names.contains(name) => {
            let mut safe_args = Vec::with_capacity(args.len());
            for a in args {
                safe_args.push(safe_onclick_arg(&a.value)?);
            }
            Some(format!("{}({})", name, safe_args.join(", ")))
        }
        ExprKind::Var(name) if is_safe_ident(name) && action_names.contains(name) => {
            Some(format!("{}()", name))
        }
        _ => None,
    }
}

fn safe_onclick_arg(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Int(v, u) => Some(format!("{}", (*v as f64) * u.map(|(_, s)| s).unwrap_or(1.0))),
        ExprKind::Float(v, u) => {
            let n = *v * u.map(|(_, s)| s).unwrap_or(1.0);
            if n.is_finite() { Some(format!("{}", n)) } else { None }
        }
        ExprKind::Bool(b) => Some(if *b { "true" } else { "false" }.into()),
        ExprKind::Str(s) => Some(js_str(s)),
        ExprKind::Unary { op: UnOp::Neg, expr } => Some(format!("(-{})", safe_onclick_arg(expr)?)),
        _ => None,
    }
}

fn collect_entry_calls(e: &DomainEntry, out: &mut Vec<String>) {
    match e {
        DomainEntry::Action { body, .. } | DomainEntry::Handler { body, .. } => collect_block_calls(body, out),
        DomainEntry::Node { args, children, .. } => {
            for a in args {
                collect_expr_calls(&a.value, out);
            }
            for c in children {
                collect_entry_calls(c, out);
            }
        }
        _ => {}
    }
}

fn collect_block_calls(b: &Block, out: &mut Vec<String>) {
    for s in &b.stmts {
        match s {
            Stmt::Let(l) => collect_expr_calls(&l.init, out),
            Stmt::Assign { index, value, .. } => {
                if let Some(i) = index { collect_expr_calls(i, out); }
                collect_expr_calls(value, out);
            }
            Stmt::Assert { cond, .. } => collect_expr_calls(cond, out),
            Stmt::Return { value, .. } => {
                if let Some(v) = value { collect_expr_calls(v, out); }
            }
            Stmt::Out { value, .. } => collect_expr_calls(value, out),
            Stmt::For { start, end, body, .. } => {
                collect_expr_calls(start, out);
                collect_expr_calls(end, out);
                collect_block_calls(body, out);
            }
            Stmt::While { cond, body, .. } => {
                collect_expr_calls(cond, out);
                collect_block_calls(body, out);
            }
            Stmt::Expr { expr, .. } => collect_expr_calls(expr, out),
        }
    }
    if let Some(t) = &b.tail {
        collect_expr_calls(t, out);
    }
}

fn collect_expr_calls(e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::NamedCall { name, args } => {
            out.push(name.clone());
            for a in args { collect_expr_calls(&a.value, out); }
        }
        ExprKind::Unary { expr, .. } => collect_expr_calls(expr, out),
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Range(lhs, rhs) | ExprKind::RangeInclusive(lhs, rhs) => {
            collect_expr_calls(lhs, out);
            collect_expr_calls(rhs, out);
        }
        ExprKind::Index { target, index } => {
            collect_expr_calls(target, out);
            collect_expr_calls(index, out);
        }
        ExprKind::List(es) => {
            for x in es { collect_expr_calls(x, out); }
        }
        ExprKind::If { cond, then_br, else_br } => {
            collect_expr_calls(cond, out);
            collect_block_calls(then_br, out);
            if let Some(el) = else_br { collect_block_calls(el, out); }
        }
        ExprKind::Block(b) => collect_block_calls(b, out),
        _ => {}
    }
}

fn stmt_to_js(s: &Stmt, state_names: &[String]) -> String {
    match s {
        Stmt::Let(l) if is_safe_ident(&l.name) => {
            format!("let {} = {};", l.name, scope_state_refs(&expr_to_js(&l.init), state_names))
        }
        Stmt::Assign { name, value, .. } if is_safe_ident(name) => {
            let target = if state_names.contains(name) { format!("S.{}", name) } else { name.clone() };
            format!("{} = {};", target, scope_state_refs(&expr_to_js(value), state_names))
        }
        Stmt::Return { value, .. } => match value {
            Some(v) => format!("return {};", scope_state_refs(&expr_to_js(v), state_names)),
            None => "return;".into(),
        },
        Stmt::Expr { expr, .. } => format!("{};", scope_state_refs(&expr_to_js(expr), state_names)),
        _ => String::new(),
    }
}

fn expr_to_js(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Int(v, u) => format!("{}", (*v as f64) * u.map(|(_, s)| s).unwrap_or(1.0)),
        ExprKind::Float(v, u) => format!("{}", *v * u.map(|(_, s)| s).unwrap_or(1.0)),
        ExprKind::Bool(b) => if *b { "true" } else { "false" }.into(),
        ExprKind::Str(s) => js_str(s),
        ExprKind::Var(n) if is_safe_ident(n) => n.clone(),
        ExprKind::Unary { op, expr } => format!("({}{})", match op { UnOp::Neg => "-", UnOp::Not => "!" }, expr_to_js(expr)),
        ExprKind::Binary { op, lhs, rhs } => {
            let l = expr_to_js(lhs);
            let r = expr_to_js(rhs);
            match op {
                BinOp::Pow => format!("Math.pow({}, {})", l, r),
                BinOp::Implies => format!("(!({}) || ({}))", l, r),
                _ => format!("({} {} {})", l, op.as_str(), r),
            }
        }
        ExprKind::NamedCall { name, args } if is_safe_ident(name) => {
            let mapped = match name.as_str() {
                "min" => "Math.min",
                "max" => "Math.max",
                "abs" => "Math.abs",
                "sqrt" => "Math.sqrt",
                "sin" => "Math.sin",
                "cos" => "Math.cos",
                "floor" => "Math.floor",
                "ceil" => "Math.ceil",
                "round" => "Math.round",
                other => other,
            };
            let al = args.iter().map(|a| expr_to_js(&a.value)).collect::<Vec<_>>().join(", ");
            format!("{}({})", mapped, al)
        }
        ExprKind::If { cond, then_br, else_br } => {
            let t = then_br.tail.as_deref().map(expr_to_js).unwrap_or_else(|| "0".into());
            let el = else_br.as_ref().and_then(|b| b.tail.as_deref()).map(expr_to_js).unwrap_or_else(|| "0".into());
            format!("(({}) ? ({}) : ({}))", expr_to_js(cond), t, el)
        }
        _ => "0".into(),
    }
}

fn scope_state_refs(js: &str, state_names: &[String]) -> String {
    let mut out = String::new();
    let chars: Vec<char> = js.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '"' || chars[i] == '\'' {
            let q = chars[i];
            out.push(q);
            i += 1;
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    out.push(chars[i]);
                } else if chars[i] == q {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let prev = out.chars().last();
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if prev != Some('.') && state_names.contains(&word) {
                out.push_str("S.");
            }
            out.push_str(&word);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
