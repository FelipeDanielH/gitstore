fn main() {
    println!("cargo:rerun-if-changed=assets/gitstore.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/gitstore.ico")
            .compile()
            .expect("could not embed the Gitstore icon");
    }
}
