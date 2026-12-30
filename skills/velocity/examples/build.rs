fn main() {
    // `velocity::policies!()` reads this directory when the crate compiles, so a policy file
    // added or removed there must rebuild the crate.
    println!("cargo:rerun-if-changed=velocity/policies");
}
