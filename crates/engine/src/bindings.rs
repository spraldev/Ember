//! typescript for everything a frontend sees as generated from the rust types

use crate::api::*;
use crate::ops::{OPERATIONS, Operation};
use std::collections::BTreeMap;
use std::fmt::Write;
use ts_rs::{Config, TS, TypeVisitor};

pub struct Collector {
    cfg: Config,
    out: BTreeMap<String, String>,
}
impl TypeVisitor for Collector {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        // primitives and arrays and maps have no file of their own
        if T::output_path().is_some() {
            let name = T::ident(&self.cfg);
            if self.out.contains_key(&name) {
                return;
            }
            let docs = T::docs().unwrap_or_default();
            self.out.insert(name, format!("{docs}export {}\n", T::decl(&self.cfg)));
        }
        T::visit_dependencies(self);
        T::visit_generics(self);
    }
}
impl Collector {
    pub fn add<T: TS + 'static + ?Sized>(&mut self) {
        self.visit::<T>();
    }
}

pub fn config() -> Config {
    // json has one number type
    // all integers in the api stay below 2^53
    Config::new().with_large_int("number")
}

pub fn typescript() -> String {
    let mut c = Collector { cfg: config(), out: BTreeMap::new() };
    for o in OPERATIONS {
        (o.collect)(&mut c);
    }
    c.add::<FrameRange>();
    c.add::<RunEvent>();
    c.add::<EngineError>();
    c.add::<EngineConfig>();

    let mut s = format!(
        "// Generated from the Rust types of lco-engine. Do not edit.\n// Regenerate: LCO_UPDATE=1 cargo test -p lco-engine --test contract\n\nexport const API_VERSION = {API_VERSION};\n\n"
    );
    for d in c.out.values() {
        s.push_str(d);
        s.push('\n');
    }
    s.push_str(
        "/** Every operation: call(name, request) resolves to response or rejects with EngineError. */\nexport interface LcoOperations {\n",
    );
    for Operation { name, doc, request, response, .. } in OPERATIONS {
        let _ = writeln!(s, "  /** {doc} */\n  {name}: {{ request: {}; response: {} }};", request(&c.cfg), response(&c.cfg));
    }
    s.push_str("  /** Replay frames in the binary format described in FRONTEND_CONTRACT.md. */\n  replay_batch: { request: FrameRange; response: ArrayBuffer };\n}\n");
    s
}
