//! Each parse and each render runs an extension's hooks on an instance
//! of its own (decision 0093): what a hook keeps belongs to one
//! document, whatever else the same options are doing.

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use zmark_core::Session;
use zmark_core::basic_html::render_with;
use zmark_core::extension::{
    CoreNode, Extension, InlineTriggerCtx, OptionDecl, OptionValue, Options, OverrideChildren,
    TreeCtx, slot,
};
use zmark_core::parser::parse_with;

/// Every hook call, as `run:hook`, where the run is the number of the
/// instance the hook was called on (0 for the registered extension).
type Log = Arc<Mutex<Vec<String>>>;

/// An extension that logs which instance each hook runs on.
struct Tracer {
    run: String,
    runs: Arc<AtomicUsize>,
    log: Log,
    scan: bool,
}

impl Tracer {
    fn new(log: &Log, scan: bool) -> Arc<Self> {
        Arc::new(Tracer {
            run: "registered".to_owned(),
            runs: Arc::default(),
            log: Arc::clone(log),
            scan,
        })
    }

    fn note(&self, hook: &str) {
        self.log
            .lock()
            .unwrap()
            .push(format!("{}:{hook}", self.run));
    }

    fn instance(&self, what: &str) -> Arc<dyn Extension> {
        let number = self.runs.fetch_add(1, Ordering::Relaxed) + 1;
        Arc::new(Tracer {
            run: format!("{what}{number}"),
            runs: Arc::clone(&self.runs),
            log: Arc::clone(&self.log),
            scan: self.scan,
        })
    }
}

impl Extension for Tracer {
    fn name(&self) -> &str {
        "tracer"
    }

    fn option_decls(&self) -> Vec<OptionDecl> {
        vec![OptionDecl {
            name: "tone".to_owned(),
            default: OptionValue::String("plain".to_owned()),
        }]
    }

    fn parse_instance(&self) -> Option<Arc<dyn Extension>> {
        Some(self.instance("parse"))
    }

    fn render_instance(&self, values: &[(String, OptionValue)]) -> Option<Arc<dyn Extension>> {
        self.note(&format!("render_instance {values:?}"));
        Some(self.instance("render"))
    }

    fn begin_parse_with(&self, _values: &[(String, OptionValue)]) {
        self.note("begin_parse");
    }

    fn inline_triggers(&self) -> &[u8] {
        b"@"
    }

    fn inline_trigger(&self, _ctx: &mut InlineTriggerCtx<'_, '_, '_, '_>) {
        self.note("inline_trigger");
    }

    fn inline_from_scan(&self) -> bool {
        self.scan
    }

    fn post_process(&self, _ctx: &mut TreeCtx<'_, '_, '_, '_>) {
        self.note("post_process");
    }

    fn begin_render(&self) {
        self.note("begin_render");
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["thematic_break".to_owned()]
    }

    fn render_kind(
        &self,
        _node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        self.note("render_kind");
        out.push_str(&slot("tracer").expect("a valid key"));
        true
    }

    fn filters_html(&self) -> bool {
        true
    }

    fn html_filter(&self, _literal: &[u8]) -> bool {
        self.note("html_filter");
        true
    }

    fn document_suffix(&self, _out: &mut String) {
        self.note("document_suffix");
    }

    fn fills_slots(&self) -> bool {
        true
    }

    fn fill_slot(&self, _key: &str, _out: &mut String) -> bool {
        self.note("fill_slot");
        true
    }
}

const SOURCE: &str = "a @b\n\n<b>\n\n---\n";

fn take(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

#[test]
fn every_hook_of_a_run_is_called_on_its_instance() {
    let log = Log::default();
    let mut options = Options::new();
    options.extension(Tracer::new(&log, false));
    let document = parse_with(SOURCE, &options);
    assert_eq!(
        take(&log),
        [
            "parse1:begin_parse",
            "parse1:inline_trigger",
            "parse1:post_process"
        ]
    );
    for number in 2..4 {
        let _ = render_with(&document, &options);
        let render = |hook: &str| format!("render{number}:{hook}");
        assert_eq!(
            take(&log),
            [
                "registered:render_instance [(\"tone\", String(\"plain\"))]".to_owned(),
                render("begin_render"),
                render("html_filter"),
                render("render_kind"),
                render("document_suffix"),
                render("fill_slot"),
            ],
            "render {number}"
        );
    }
}

#[test]
fn a_render_instance_gets_the_option_values_of_its_render() {
    let log = Log::default();
    let tracer = Tracer::new(&log, false);
    let toned = |tone: &str| {
        let mut options = Options::new();
        options.extension(tracer.clone());
        options
            .set_extension_option("tracer", "tone", OptionValue::String(tone.to_owned()))
            .expect("a declared option");
        options
    };
    let (loud, quiet) = (toned("loud"), toned("quiet"));
    let document = parse_with("a\n", &loud);
    parse_with("a\n", &quiet);
    take(&log);
    let _ = render_with(&document, &loud);
    assert_eq!(
        take(&log)[0],
        "registered:render_instance [(\"tone\", String(\"loud\"))]"
    );
}

/// One-call HTML calls the inline hooks as the leaves render, on the
/// parse's instance all the same.
#[test]
fn one_call_html_keeps_the_parse_and_the_render_apart() {
    let log = Log::default();
    let mut options = Options::new();
    options.extension(Tracer::new(&log, true));
    let mut session = Session::new();
    for (parse, render) in [(1, 2), (3, 4)] {
        session.to_html(SOURCE, &options).expect("short input");
        let calls = take(&log);
        assert!(
            calls.contains(&format!("parse{parse}:inline_trigger")),
            "{calls:?}"
        );
        for call in &calls {
            let (run, hook) = call.split_once(':').expect("run:hook");
            let expected = match hook {
                "begin_parse" | "inline_trigger" | "post_process" => format!("parse{parse}"),
                "begin_render" | "html_filter" | "render_kind" | "document_suffix"
                | "fill_slot" => format!("render{render}"),
                _ => "registered".to_owned(),
            };
            assert_eq!(run, expected, "{hook} in {calls:?}");
        }
    }
}

/// Options whose extensions keep no state run as they are: nothing is
/// copied for a parse or a host call.
#[test]
fn extensions_without_instances_are_called_themselves() {
    struct Plain;
    impl Extension for Plain {
        fn name(&self) -> &str {
            "plain"
        }
    }
    let mut options = Options::new();
    assert!(matches!(options.begin_parse(), Cow::Borrowed(_)));
    assert!(matches!(options.for_call(), Cow::Borrowed(_)));
    options.extension(Arc::new(Plain));
    assert!(matches!(options.begin_parse(), Cow::Borrowed(_)));
    assert!(matches!(options.for_call(), Cow::Borrowed(_)));
}

/// Counts the thematic breaks of the document it renders, and embeds
/// another document, through the same options, at the first.
struct Counter {
    count: Mutex<usize>,
    options: Arc<OnceLock<Options>>,
}

impl Extension for Counter {
    fn name(&self) -> &str {
        "counter"
    }

    fn render_instance(&self, _values: &[(String, OptionValue)]) -> Option<Arc<dyn Extension>> {
        Some(Arc::new(Counter {
            count: Mutex::new(0),
            options: Arc::clone(&self.options),
        }))
    }

    fn render_kinds(&self) -> Vec<String> {
        vec!["thematic_break".to_owned()]
    }

    fn render_kind(
        &self,
        node: &CoreNode<'_>,
        _children: &mut OverrideChildren<'_, '_>,
        out: &mut String,
    ) -> bool {
        let number = {
            let mut count = self.count.lock().unwrap();
            *count += 1;
            *count
        };
        out.push_str(&format!("<hr id=\"{number}\">\n"));
        if node.source.starts_with("outer") && number == 1 {
            let options = self.options.get().expect("set before the render");
            out.push_str(&render_with(&parse_with("---\n\n---\n", options), options));
        }
        true
    }

    fn document_suffix(&self, out: &mut String) {
        out.push_str(&format!("<!-- {} -->\n", self.count.lock().unwrap()));
    }
}

#[test]
fn a_render_inside_a_hook_leaves_the_outer_renders_state_alone() {
    let cell = Arc::new(OnceLock::new());
    let mut options = Options::new();
    options.extension(Arc::new(Counter {
        count: Mutex::new(0),
        options: Arc::clone(&cell),
    }));
    assert!(cell.set(options.clone()).is_ok());
    let html = render_with(&parse_with("outer\n\n---\n\n---\n", &options), &options);
    assert_eq!(
        html,
        "<p>outer</p>\n<hr id=\"1\">\n<hr id=\"1\">\n<hr id=\"2\">\n<!-- 2 -->\n\
         <hr id=\"2\">\n<!-- 2 -->\n"
    );
}
