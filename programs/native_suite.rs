//! Small run settings for tools/native_android_proof.sh.
fn main() -> Result<(), String> {
    print!("{}", dine::emit_suite(16, 2)?);
    Ok(())
}
