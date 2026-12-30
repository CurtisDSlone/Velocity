// Tests may touch the file system and the clock; the code that ships may not, outside a binding.
// See clippy.toml.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        clippy::disallowed_macros
    )
)]

mod composition;
mod {{module}};

use velocity::{LocalTransitionMonitor, Session};

fn main() {
    let mut monitor =
        LocalTransitionMonitor::new(&composition::composition(), composition::policies())
            .expect("valid composition and policies");
    let mut session = Session::new("run", concat!("{{name}}@", env!("CARGO_PKG_VERSION")));

    // Replace the fake with a production binding when there is one.
    let component = {{module}}::{{Component}} {
        port: {{module}}::Fake{{Port}},
    };
    let invocation = session.invocation(&monitor, "{{method}}"){{approved}};
    match component.{{method}}(&mut monitor, &invocation, "world".to_owned()) {
        Ok(receipt) => println!("{}", receipt.output),
        Err(error) => {
            eprintln!("{{name}}: {error}");
            std::process::exit(1);
        }
    }
}
