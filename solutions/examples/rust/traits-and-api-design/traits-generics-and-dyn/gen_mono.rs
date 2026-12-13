// aux: writes the programs behind the monomorphisation table: `gen_mono <N> generic|dyn > prog.rs`
use std::env;
use std::fmt::Write;

const BODY: &str = r#"    let mut sorted: Vec<(&str, f64)> = items.iter().map(|m| (m.name(), m.value())).collect();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
    let total: f64 = sorted.iter().map(|p| p.1).sum();
    let mut out = String::new();
    for (name, v) in &sorted {
        let _ = writeln!(out, "{name:<20} {v:>12.3} {:>6.1}%", 100.0 * v / total);
    }
    let _ = writeln!(out, "{} metrics, total {total:.3}", sorted.len());
    out"#;

fn main() {
    let args: Vec<String> = env::args().collect();
    let n: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(10);
    let generic = args.get(2).map(String::as_str) != Some("dyn");
    let mut p = String::new();
    p.push_str("use std::fmt::Write;\nuse std::hint::black_box;\n\n");
    p.push_str(
        "pub trait Metric {\n    fn name(&self) -> &str;\n    fn value(&self) -> f64;\n}\n\n",
    );
    for i in 0..n {
        let _ = writeln!(p, "pub struct M{i} {{ pub name: String, pub v: f64 }}");
        let _ = writeln!(p, "impl Metric for M{i} {{");
        let _ = writeln!(p, "    fn name(&self) -> &str {{ &self.name }}");
        let _ = writeln!(p, "    fn value(&self) -> f64 {{ self.v * {}.0 }}", i + 1);
        p.push_str("}\n");
    }
    p.push_str("#[inline(never)]\n");
    if generic {
        p.push_str("pub fn report<M: Metric>(items: &[M]) -> String {\n");
    } else {
        p.push_str("pub fn report(items: &[&dyn Metric]) -> String {\n");
    }
    let _ = writeln!(p, "{BODY}\n}}\n\nfn main() {{\n    let mut n = 0;");
    for i in 0..n {
        let make = format!("M{i} {{ name: black_box(\"m{i}\").to_string(), v: black_box(1.5) }}");
        if generic {
            let _ = writeln!(p, "    n += report(&[{make}]).len();");
        } else {
            let _ = writeln!(p, "    n += report(&[&{make} as &dyn Metric]).len();");
        }
    }
    p.push_str("    println!(\"{n}\");\n}\n");
    print!("{p}");
}
