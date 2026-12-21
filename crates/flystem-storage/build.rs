const ENV_KEY: &str = "FLYSTEM_STORAGE_TABLE_PREFIX";
const DEFAULT_PREFIX: &str = "sys_";

fn main() {
    let prefix = std::env::var(ENV_KEY).unwrap_or_else(|_| DEFAULT_PREFIX.to_string());
    println!("cargo:rustc-env={ENV_KEY}={prefix}");
    println!("cargo:rerun-if-env-changed={ENV_KEY}");
    flystem_codegen_build::run();
}
