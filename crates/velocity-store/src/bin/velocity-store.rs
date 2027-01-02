// file-kw: store inspect debug verify command

use std::env;
use velocity_store::{ObjectId, Store};

fn main() {
    let mut args = env::args().skip(1);
    let Some(command) = args.next() else { usage() };
    let Some(root) = args.next() else { usage() };
    let store = Store::open(root).unwrap_or_else(|error| die(error));
    match command.as_str() {
        "refs" => {
            for (name, id) in store.refs().unwrap_or_else(|error| die(error)) {
                println!("{id:?}\t{name}");
            }
        }
        "verify" => {
            store.verify_refs().unwrap_or_else(|error| die(error));
            println!("store refs intact");
        }
        "show" => {
            let Some(hash) = args.next() else { usage() };
            let id = ObjectId::from_hex(&hash).unwrap_or_else(|error| die(error));
            let object = store.get(&id).unwrap_or_else(|error| die(error));
            println!(
                "id={}\nkind={:?}\npayload_bytes={}",
                id.as_str(),
                object.kind,
                object.payload.len()
            );
        }
        _ => usage(),
    }
}

fn usage() -> ! {
    eprintln!("usage: velocity-store <refs|verify|show> <store-dir> [object-hash]");
    std::process::exit(2);
}

fn die(error: impl std::fmt::Display) -> ! {
    eprintln!("velocity-store: {error}");
    std::process::exit(1);
}
