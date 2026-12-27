//! Source for the optimization-level benchmark in tools/bench_native_codegen.py.
fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut number = || args.next().and_then(|s| s.parse::<u32>().ok());
    let usage = "expected iterations and samples";
    let iterations = number().ok_or(usage)?;
    let samples = number().ok_or(usage)?;
    if args.next().is_some() {
        return Err(usage.into());
    }
    print!("{}", dine::emit_loop(iterations, samples)?);
    Ok(())
}
