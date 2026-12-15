// Numbers for the tools' answers, the way Russian writes them: «850 м», «12,4 км», «415 377 км», «1,25 а.е.», «120,5 м³»,
// «27 %» — groups of three by a no-break space, a decimal comma (as the game's own pages write them).
use ray_proto::motion::AU;

/// x with at most `digits` decimals (no trailing zeros), grouped
pub fn num(x: f64, digits: usize) -> String {
    if !x.is_finite() { return "—".into(); }
    let s = format!("{:.*}", digits, x.abs());
    let (whole, frac) = s.split_once('.').map(|(w, f)| (w.to_string(), f.trim_end_matches('0').to_string())).unwrap_or((s.clone(), String::new()));
    let mut g = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 { g.push('\u{a0}'); }
        g.push(c);
    }
    let neg = x < 0.0 && (!whole.trim_start_matches('0').is_empty() || !frac.is_empty());
    format!("{}{g}{}", if neg { "-" } else { "" }, if frac.is_empty() { String::new() } else { format!(",{frac}") })
}
/// a whole number
pub fn int(x: f64) -> String { num(x.round(), 0) }

/// a distance as a person reads it
pub fn dist_text(m: f64) -> String {
    if !m.is_finite() { return "—".into(); }
    if m < 1000.0 { return format!("{} м", int(m)); }
    if m < 100_000.0 { return format!("{} км", num(m / 1000.0, 1)); }
    if m < 0.05 * AU { return format!("{} км", int(m / 1000.0)); }
    format!("{} а.е.", num(m / AU, 2))
}
pub fn vol_text(v: f64) -> String { format!("{} м³", num(v, 1)) }
pub fn pct_text(x: f64) -> String { format!("{} %", int(x * 100.0)) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_as_russian_writes_them() {
        assert_eq!(dist_text(850.4), "850 м");
        assert_eq!(dist_text(12_400.0), "12,4 км");
        assert_eq!(dist_text(415_377_000.0), "415\u{a0}377 км");
        assert_eq!(dist_text(1.25 * AU), "1,25 а.е.");
        assert_eq!(dist_text(f64::INFINITY), "—");
        assert_eq!(vol_text(120.5), "120,5 м³");
        assert_eq!(vol_text(3000.0), "3\u{a0}000 м³");
        assert_eq!(pct_text(0.27), "27 %");
        assert_eq!(num(-1500.0, 0), "-1\u{a0}500");
    }
}
