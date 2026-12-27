//! Explicit timing runs. Regular cargo test runs only correctness checks.
fn main() -> Result<(), String> {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    // Cargo adds --bench when running a custom harness.
    if args.last().map(String::as_str) == Some("--bench") {
        args.pop();
    }
    let usage = "cargo bench --bench execution -- interpreter [N] [SAMPLES] [--uncached] | cpu [N] [SAMPLES] | compare [N] [SAMPLES]";
    let Some((mode, values)) = args.split_first() else {
        println!("{usage}");
        return Ok(());
    };
    let mut cached = true;
    let mut counts = Vec::new();
    for arg in values {
        if mode == "interpreter" && arg == "--uncached" && cached {
            cached = false;
        } else {
            counts.push(arg.parse::<u32>().map_err(|_| usage)?);
        }
    }
    if counts.len() > 2 {
        return Err(usage.into());
    }
    let (n, s) = if mode == "interpreter" {
        (1000, 3)
    } else {
        (10000, 5)
    };
    let n = counts.first().copied().unwrap_or(n);
    let s = counts.get(1).copied().unwrap_or(s);
    let report = match mode.as_str() {
        "interpreter" => dine::benchmark_mode(n, s, cached),
        "cpu" => dine::cpu_benchmark(n, s),
        "compare" => dine::compare_backends(n, s),
        _ => return Err(usage.into()),
    }?;
    println!("{report}");
    Ok(())
}
