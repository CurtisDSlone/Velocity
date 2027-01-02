//! `velocity-find <words>`: finds the code that does a thing, in a directory of any language.
// file-kw: standalone command line entry point

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match velocity_find::run(&args) {
        Ok(code) => std::process::exit(code),
        Err(why) => {
            eprintln!("{why}\nusage: velocity-find {}", velocity_find::USAGE);
            std::process::exit(2);
        }
    }
}
