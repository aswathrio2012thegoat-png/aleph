use crate::ast::*;
use crate::domains::{get_arg_num, get_arg_str, html_escape};
use crate::printer::format_expr_str;
use crate::types::VerificationReport;

/// Compile an `app` or `web` domain declaration into a single zero-dependency HTML/CSS/JS bundle.
pub fn build_web_html(d: &DomainDecl, report: &VerificationReport) -> String {
    let mut state_decls = Vec::new();
    let mut invariants = Vec::new();
    let mut actions = Vec::new();
    let mut ui_children: Vec<DomainEntry> = Vec::new();

    for e in &d.entries {
        match e {
            DomainEntry::State { name, init, .. } => {
                state_decls.push((name.clone(), expr_to_js(init)));
            }
            DomainEntry::Invariant { cond, .. } => {
                invariants.push((format_expr_str(cond), expr_to_js(cond)));
            }
            DomainEntry::Action { name, params, body, .. } => {
                actions.push((name.clone(), params.clone(), body.clone()));
            }
            DomainEntry::Node { name, children, .. } if name == "ui" || name == "view" || name == "page" => {
                ui_children.extend(children.clone());
            }
            other @ DomainEntry::Node { .. } => ui_children.push(other.clone()),
            _ => {}
        }
    }

    let state_names: Vec<String> = state_decls.iter().map(|(n, _)| n.clone()).collect();
    let mut html_body = String::new();
    let mut bindings = Vec::new();
    for node in &ui_children {
        render_ui_node(node, &state_names, &mut html_body, &mut bindings);
    }

    let mut js_state = String::from("const S = {\n");
    for (n, init) in &state_decls {
        js_state.push_str(&format!("  {}: {},\n", n, init));
    }
    js_state.push_str("};\n");

    let mut js_actions = String::new();
    for (aname, params, body) in &actions {
        let plist = params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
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
        js_actions = js_actions,
        js_invs = js_invs,
        js_render = js_render,
    )
}

fn render_ui_node(
    entry: &DomainEntry,
    state_names: &[String],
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
                render_ui_node(c, state_names, out, bindings);
            }
            out.push_str("</div>\n");
        }
        "row" | "col" | "grid" | "nav" => {
            out.push_str(&format!("<div class=\"{}\">", name));
            for c in children {
                render_ui_node(c, state_names, out, bindings);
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
            bindings.push(format!(
                "document.getElementById('{id}').textContent = {unit_prefix}Number({expr}).toLocaleString(undefined, {{maximumFractionDigits:2}}){unit_suffix};",
                id = id,
                expr = expr,
                unit_prefix = if unit == "$" { "'$' + " } else { "" },
                unit_suffix = if unit != "$" && !unit.is_empty() { format!(" + ' {}'", unit) } else { String::new() }
            ));
        }
        "btn" | "button" => {
            let lbl = get_arg_str(args, "label", 0).or_else(|| label.clone()).unwrap_or_else(|| "Run".into());
            let onclick = args
                .iter()
                .find(|a| a.key.as_deref() == Some("on_click"))
                .map(|a| expr_to_js(&a.value))
                .unwrap_or_default();
            out.push_str(&format!(
                "<button onclick=\"{}\">{}</button>\n",
                html_escape(&onclick),
                html_escape(&lbl)
            ));
        }
        "slider" => {
            let id = format!("sl_{}", bindings.len());
            let lbl = get_arg_str(args, "label", 0).unwrap_or_else(|| "Value".into());
            let bind = get_arg_str(args, "bind", 1).unwrap_or_else(|| "x".into());
            let min = get_arg_num(args, "min", 2).unwrap_or(0.0);
            let max = get_arg_num(args, "max", 3).unwrap_or(100.0);
            out.push_str(&format!(
                "<label class=\"ctrl\"><span>{} (<strong id=\"{id}_v\"></strong>)</span><input id=\"{id}\" type=\"range\" min=\"{min}\" max=\"{max}\" oninput=\"S.{bind}=Number(this.value);render()\"></label>\n",
                html_escape(&lbl), id = id, min = min, max = max, bind = bind
            ));
            bindings.push(format!(
                "document.getElementById('{id}').value = S.{bind}; document.getElementById('{id}_v').textContent = Math.round(S.{bind}*100)/100;",
                id = id, bind = bind
            ));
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
                render_ui_node(c, state_names, out, bindings);
            }
            out.push_str("</div>\n");
        }
    }
}

fn stmt_to_js(s: &Stmt, state_names: &[String]) -> String {
    match s {
        Stmt::Let(l) => format!("let {} = {};", l.name, scope_state_refs(&expr_to_js(&l.init), state_names)),
        Stmt::Assign { name, value, .. } => {
            let target = if state_names.contains(name) { format!("S.{}", name) } else { name.clone() };
            format!("{} = {};", target, scope_state_refs(&expr_to_js(value), state_names))
        }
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
        ExprKind::Var(n) => n.clone(),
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
        ExprKind::NamedCall { name, args } => {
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

fn js_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}
