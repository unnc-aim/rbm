fn main() {
    println!("cargo:rerun-if-env-changed=RBM_RELEASE_VERSION");
    println!("cargo:rerun-if-env-changed=RBM_BUILD_TIMESTAMP_SECS");

    // Release tooling injects an authoritative timestamp. Generating one here
    // would be misleading because Cargo caches build-script output across
    // subsequent source rebuilds.
    if let Ok(value) = std::env::var("RBM_BUILD_TIMESTAMP_SECS") {
        value
            .parse::<u64>()
            .expect("RBM_BUILD_TIMESTAMP_SECS must be an unsigned integer");
        println!("cargo:rustc-env=BUILD_TIMESTAMP_SECS={value}");
    }
}
