//! The curve Retouch and Astro draw through points.

/// Natural cubic spline through points (0-255 both ways), as Photoshop's Curves.
pub fn curve_table(points: &[[f64; 2]]) -> Vec<f32> {
    let mut p = points.to_vec();
    p.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    let n = p.len();
    if n < 2 {
        return (0..256).map(|i| (i as f64 / 255.0) as f32).collect();
    }
    let x: Vec<f64> = p.iter().map(|q| q[0]).collect();
    let y: Vec<f64> = p.iter().map(|q| q[1]).collect();
    let nz = |v: f64| if v == 0.0 { 1.0 } else { v };
    let mut m = vec![0f64; n];
    if n > 2 {
        let (mut a, mut b, mut c, mut d) = (vec![0f64; n], vec![0f64; n], vec![0f64; n], vec![0f64; n]);
        for i in 1..n - 1 {
            a[i] = x[i] - x[i - 1];
            b[i] = 2.0 * (x[i + 1] - x[i - 1]);
            c[i] = x[i + 1] - x[i];
            d[i] = 6.0 * ((y[i + 1] - y[i]) / nz(x[i + 1] - x[i]) - (y[i] - y[i - 1]) / nz(x[i] - x[i - 1]));
        }
        for i in 2..n - 1 {
            let w = a[i] / b[i - 1];
            b[i] -= w * c[i - 1];
            d[i] -= w * d[i - 1];
        }
        for i in (1..n - 1).rev() {
            m[i] = (d[i] - c[i] * m[i + 1]) / b[i];
        }
    }
    (0..256)
        .map(|vi| {
            let v = vi as f64;
            let r = if v <= x[0] {
                y[0]
            } else if v >= x[n - 1] {
                y[n - 1]
            } else {
                let mut i = 0;
                while x[i + 1] < v {
                    i += 1;
                }
                let h = nz(x[i + 1] - x[i]);
                let t = (v - x[i]) / h;
                (1.0 - t) * y[i] + t * y[i + 1] + ((((1.0 - t).powi(3) - (1.0 - t)) * m[i] + (t.powi(3) - t) * m[i + 1]) * h * h) / 6.0
            };
            (255f64.min(0f64.max(r)) / 255.0) as f32
        })
        .collect()
}
