use anyhow::{bail, Context, Result};
use dssim::Dssim;
use image::{GenericImageView, ImageBuffer, Rgb, Rgba};
use rgb::RGBA8;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct VisualCheckResult {
    pub matched: bool,
    pub dssim_score: f64,
    pub updated_baseline: bool,
    pub diff_path: Option<PathBuf>,
}

/// Computes perceptual DSSIM distance between two PNG/image files (0.0 = identical).
pub fn compute_dssim(path_a: &Path, path_b: &Path) -> Result<f64> {
    let img_a = image::open(path_a)
        .with_context(|| format!("Failed to open image {}", path_a.display()))?
        .to_rgba8();
    let img_b = image::open(path_b)
        .with_context(|| format!("Failed to open image {}", path_b.display()))?
        .to_rgba8();

    let (wa, ha) = img_a.dimensions();
    let (wb, hb) = img_b.dimensions();
    if wa != wb || ha != hb {
        bail!(
            "Image dimensions differ: {} ({wa}x{ha}) vs {} ({wb}x{hb})",
            path_a.display(),
            path_b.display()
        );
    }

    let attr = Dssim::new();
    let pixels_a: Vec<RGBA8> = img_a
        .pixels()
        .map(|Rgba([r, g, b, a])| RGBA8::new(*r, *g, *b, *a))
        .collect();
    let pixels_b: Vec<RGBA8> = img_b
        .pixels()
        .map(|Rgba([r, g, b, a])| RGBA8::new(*r, *g, *b, *a))
        .collect();

    let dssim_a = attr
        .create_image_rgba(&pixels_a, wa as usize, ha as usize)
        .ok_or_else(|| anyhow::anyhow!("Failed to build DSSIM image from {}", path_a.display()))?;
    let dssim_b = attr
        .create_image_rgba(&pixels_b, wb as usize, hb as usize)
        .ok_or_else(|| anyhow::anyhow!("Failed to build DSSIM image from {}", path_b.display()))?;

    let (val, _) = attr.compare(&dssim_a, dssim_b);
    Ok(val.into())
}

/// Generates a side-by-side / highlighted pixel diff image where changed pixels glow magenta.
pub fn generate_diff_image(expected_path: &Path, actual_path: &Path, out_path: &Path) -> Result<()> {
    let exp = image::open(expected_path)?.to_rgba8();
    let act = image::open(actual_path)?.to_rgba8();
    let w = exp.width().min(act.width());
    let h = exp.height().min(act.height());

    let mut diff: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let pe = exp.get_pixel(x, y);
            let pa = act.get_pixel(x, y);
            let delta = (pe[0] as i32 - pa[0] as i32).abs()
                + (pe[1] as i32 - pa[1] as i32).abs()
                + (pe[2] as i32 - pa[2] as i32).abs();
            if delta > 12 {
                diff.put_pixel(x, y, Rgb([255, 0, 200]));
            } else {
                let lum = ((pa[0] as u32 + pa[1] as u32 + pa[2] as u32) / 6) as u8;
                diff.put_pixel(x, y, Rgb([lum, lum, lum]));
            }
        }
    }

    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    diff.save(out_path)
        .with_context(|| format!("Failed to save diff image {}", out_path.display()))?;
    Ok(())
}

/// Compares `actual_path` against `baseline_path` using perceptual `dssim`, or updates the baseline
/// when `update_snapshots` is true.
pub fn compare_or_update_snapshot(
    actual_path: &Path,
    baseline_path: &Path,
    diff_dir: &Path,
    name: &str,
    max_dssim: f64,
    update_snapshots: bool,
) -> Result<VisualCheckResult> {
    if update_snapshots {
        if let Some(parent) = baseline_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(actual_path, baseline_path).with_context(|| {
            format!(
                "Failed to update snapshot baseline {}",
                baseline_path.display()
            )
        })?;
        return Ok(VisualCheckResult {
            matched: true,
            dssim_score: 0.0,
            updated_baseline: true,
            diff_path: None,
        });
    }

    if !baseline_path.exists() {
        bail!(
            "Golden snapshot baseline missing: {} (run `mc-test update-snapshots` to create it)",
            baseline_path.display()
        );
    }

    let score = compute_dssim(baseline_path, actual_path)?;
    if score <= max_dssim {
        return Ok(VisualCheckResult {
            matched: true,
            dssim_score: score,
            updated_baseline: false,
            diff_path: None,
        });
    }

    std::fs::create_dir_all(diff_dir)?;
    let expected_copy = diff_dir.join(format!("{name}.expected.png"));
    let actual_copy = diff_dir.join(format!("{name}.actual.png"));
    let diff_out = diff_dir.join(format!("{name}.diff.png"));
    let _ = std::fs::copy(baseline_path, &expected_copy);
    let _ = std::fs::copy(actual_path, &actual_copy);
    let _ = generate_diff_image(baseline_path, actual_path, &diff_out);

    Ok(VisualCheckResult {
        matched: false,
        dssim_score: score,
        updated_baseline: false,
        diff_path: Some(diff_out),
    })
}

/// Verifies an image is not completely uniform/blank.
pub fn assert_non_blank_image(path: &Path) -> Result<()> {
    let img = image::open(path)
        .with_context(|| format!("Failed to open image {}", path.display()))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        bail!("Image {} has zero dimensions ({w}x{h})", path.display());
    }
    let rgb = img.to_rgb8();
    let first = rgb.get_pixel(0, 0);
    if !rgb.pixels().any(|p| p != first) {
        bail!("Image {} is completely uniform/blank ({:?})", path.display(), first);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn dssim_detects_identical_and_different_images() {
        let dir = TempDir::new().unwrap();
        let a = dir.path().join("a.png");
        let b = dir.path().join("b.png");
        let c = dir.path().join("c.png");
        let diff = dir.path().join("diff.png");

        let mut img1: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(32, 32);
        let mut img2: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(32, 32);
        for y in 0..32 {
            for x in 0..32 {
                img1.put_pixel(x, y, Rgb([(x * 8) as u8, (y * 8) as u8, 128]));
                let r = if x < 16 { 255 } else { (x * 8) as u8 };
                img2.put_pixel(x, y, Rgb([r, 20, 40]));
            }
        }
        img1.save(&a).unwrap();
        img1.save(&b).unwrap();
        img2.save(&c).unwrap();

        let same = compute_dssim(&a, &b).unwrap();
        assert!(same < 1e-6, "identical images should have ~0 dssim, got {same}");

        let different = compute_dssim(&a, &c).unwrap();
        assert!(different > 0.05, "different images should have >0.05 dssim, got {different}");

        generate_diff_image(&a, &c, &diff).unwrap();
        assert!(diff.exists());
    }
}
