//! The scripts of the person run on the site that they were written for, and nowhere else: also when the
//! page goes away at the last moment. They run in WebKit's own JavaScript engine.
#![cfg(target_os = "linux")]

use gunwale::userscripts::{UserScriptRule, scripts, styles};
use javascriptcore::{Context, ContextExt, ExceptionExt};

/// What the page at `address` sees of a rule that was compared with `compared`.
fn ran(compared: &str, address: &str, top: bool) -> String {
    let rules = [UserScriptRule {
        pattern: "bank.example".into(),
        css: "p{}".into(),
        js: "ran += 'script;'".into(),
        ..Default::default()
    }];
    let context = Context::new();
    let page = format!(
        "var ran = '', window = {{ location: {{ origin: '{address}' }} }}; window.top = {};
         function CSSStyleSheet() {{ ran += 'style;'; this.replaceSync = function () {{}}; }}
         var console = {{ error: function (_, e) {{ throw e; }} }};
         var document = {{ readyState: 'complete', adoptedStyleSheets: [], getElementById: function () {{ return null; }} }};",
        if top { "window" } else { "{}" }
    );
    let mut code = vec![page];
    code.extend(styles(&rules, compared));
    code.extend(scripts(&rules, compared));
    code.push("ran".into());
    let mut answer = String::new();
    for code in code {
        answer = context.evaluate(&code).map(|a| a.to_string()).unwrap_or_default();
        if let Some(e) = context.exception() {
            panic!("{}\n{code}", e.report().unwrap_or_default());
        }
    }
    answer
}

#[test]
fn a_rule_runs_only_on_its_site() {
    let bank = "https://bank.example/account?id=1";
    assert_eq!(ran(bank, "https://bank.example", true), "style;script;");
    // The page went on after the rule was found and before the engine ran the script.
    for other in ["https://evil.example", "http://bank.example", "https://bank.example:8443", "https://www.bank.example", "null"] {
        assert_eq!(ran(bank, other, true), "", "{other}");
    }
    assert_eq!(ran(bank, "https://bank.example", false), "", "a frame is another page");
    assert_eq!(ran("https://evil.example/", "https://evil.example", true), "", "the rule is not for it");
}
