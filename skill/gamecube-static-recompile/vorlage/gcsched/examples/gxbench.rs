//! Spielt mit GC_FIFOCAP mitgeschnittene Frames ab: Zeit pro Frame und Bildvergleich gegen eine Referenz.
//!   cargo run --release --example gxbench -- [-n 60] [--prof] [--scale 1..4] [--save DIR] [--ref DIR] a.gxf b.gxf ...
use gcsched::gx::{capture::Replay, PROF, PROF_ON};
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    let (mut n, mut save, mut refd, mut files) = (60usize, None, None, vec![]);
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-n" => n = it.next().unwrap().parse().unwrap(),
            "--prof" => PROF_ON.store(true, Relaxed),   // Aufschlüsselung; kostet selbst Zeit
            "--scale" => gcsched::RES.store(it.next().unwrap().parse().unwrap(), Relaxed),
            "--save" => save = it.next(), "--ref" => refd = it.next(),
            _ => files.push(a),
        }
    }
    println!("{:<24} {:>7} {:>7} {:>7} {:>7} {:>7}  {:<44} {}", "Frame", "CPU med", "p95", "max", "+GPUmed", "p95", "Anteile ms (prim/setup/submit/copy/present)", "Bildabweichung");
    let mut sum = 0.0;
    for f in &files {
        let mut r = Replay::open(f).unwrap();
        for _ in 0..5 { r.run(); }   // Shader, Texturen, Caches aufwärmen
        for p in &PROF { p.store(0, Relaxed); }
        // Nach jedem Durchlauf auf die GPU warten: `run` ist damit reine CPU-Zeit, der Rest das Nachlaufen der GPU
        let mut g = vec![];
        let mut t: Vec<f64> = (0..n).map(|_| {
            let t0 = std::time::Instant::now(); r.run(); let c = t0.elapsed().as_secs_f64() * 1e3;
            r.wait_gpu(); g.push(t0.elapsed().as_secs_f64() * 1e3 - c); c
        }).collect();
        g.sort_by(|a, b| a.total_cmp(b));
        let pr: Vec<String> = [2, 3, 4, 5, 6].iter().map(|&i| format!("{:.1}", PROF[i].load(Relaxed) as f64 / 1e6 / n as f64)).collect();
        t.sort_by(|a, b| a.total_cmp(b));
        let name = std::path::Path::new(f).file_stem().unwrap().to_string_lossy().to_string();
        let (px, w, h) = r.image();
        let img: Vec<u8> = px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
        let mut diff = String::new();
        if let Some(d) = &refd {
            let b = std::fs::read(format!("{d}/{name}.ppm")).unwrap(); let b = &b[b.len() - img.len()..];
            let mx = img.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            let px = img.chunks(3).zip(b.chunks(3)).filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 8)).count();
            diff = format!("max {mx}, {px} Pixel > 8");
        }
        if let Some(d) = &save { std::fs::create_dir_all(d).unwrap(); let mut o = format!("P6\n{w} {h}\n255\n").into_bytes(); o.extend(&img); std::fs::write(format!("{d}/{name}.ppm"), o).unwrap(); }
        println!("{:<24} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>7.2}  {:<44} {}", name, t[n / 2], t[n * 95 / 100], t[n - 1], g[n / 2], g[n * 95 / 100], pr.join(" / "), diff);
        sum += t[n / 2];
    }
    println!("Summe Median {:.2} ms", sum);
}
