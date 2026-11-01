use std::path::PathBuf;
use std::time::Instant;

use warp_ripgrep::search::{Overlay, SearchOptions, search_blocking};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(pattern) = args.next() else {
        eprintln!("Usage: test_search <pattern> [paths...]");
        std::process::exit(1);
    };
    let roots: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let options = SearchOptions {
        pattern,
        ..Default::default()
    };

    let start = Instant::now();
    let (tx, rx) = async_channel::unbounded();
    let first = std::thread::spawn(move || {
        let first = rx.recv_blocking().ok().map(|_| start.elapsed());
        while rx.recv_blocking().is_ok() {}
        first
    });
    let count = search_blocking(&options, &roots, &Overlay::new(), &tx)?;
    drop(tx);
    let total = start.elapsed();
    println!(
        "{count} matches, first after {:?}, done after {total:?}",
        first.join().unwrap()
    );
    Ok(())
}
