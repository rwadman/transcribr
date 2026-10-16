//! `cargo xtask eval`: accuracy report over the corpus. Recognition doesn't exist yet,
//! so for now this prints the report format with zeros.

use std::path::Path;

fn count_dirs(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0)
}

pub fn run() -> anyhow::Result<()> {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("corpus");
    println!(
        "corpus: {} scores with ground truth, {} PDFs without",
        count_dirs(&corpus.join("scores")),
        count_dirs(&corpus.join("inputs"))
    );
    println!();
    println!(
        "{:<28} {:>10} {:>10} {:>10} {:>10}",
        "metric", "measures", "pitch", "duration", "rest"
    );
    println!(
        "{:<28} {:>10} {:>10} {:>10} {:>10}",
        "(no recognizer yet)", 0, "0.0%", "0.0%", "0.0%"
    );
    println!();
    println!("Recognition does not exist yet (M1+); this prints the report format and zeros.");
    Ok(())
}
