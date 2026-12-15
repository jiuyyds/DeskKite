fn main() {
    println!("cargo:rerun-if-env-changed=DESKKITE_BUILD");
    let build = std::env::var("DESKKITE_BUILD")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&v| v > 0)
        .unwrap_or(1);
    println!("cargo:rustc-env=DESKKITE_BUILD={build}");
}
