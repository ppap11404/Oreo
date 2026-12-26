//! HUD rectangles represent layout and hit testing. The pixel delta is
//! available separately, since e.g. a text box may contain empty pixels.
use super::*;

fn outline(dst: &mut RgbaImage, bounds: [f32; 4], colour: [u8; 4]) {
    let [x, y, w, h] = bounds;
    if w <= 0. || h <= 0. {
        return;
    }
    let (width, height) = dst.dimensions();
    let scale =
        |a: f32, b: f32, limit: u32| ((a.floor() as u32).min(limit), (b.ceil() as u32).min(limit));
    let (x1, x2) = scale(x, x + w, width);
    let (y1, y2) = scale(y, y + h, height);
    if x2 <= x1 || y2 <= y1 {
        return;
    }
    let c = Rgba(colour);
    for i in x1..x2 {
        dst.put_pixel(i, y1, c);
        dst.put_pixel(i, y2 - 1, c);
    }
    for j in y1..y2 {
        dst.put_pixel(x1, j, c);
        dst.put_pixel(x2 - 1, j, c);
    }
}

impl Capture {
    pub(super) fn draw_hud(&self) -> Result<DynamicImage> {
        let mut img = self.native("final")?.into_rgba8();
        let [ox, oy] = self.origin()?.map(|v| v as f32);
        let [sx, sy]: [f32; 2] = serde_json::from_value(self.meta["geometry"]["uiScale"].clone())?;
        ensure!(
            sx > 0. && sy > 0. && sx <= 64. && sy <= 64.,
            "invalid UI scale"
        );
        let [x, y, w, h]: [u32; 4] =
            serde_json::from_value(self.meta["geometry"]["tactical"].clone())?;
        outline(
            &mut img,
            [ox + x as f32, oy + y as f32, w as f32, h as f32],
            [238, 238, 238, 255],
        );
        for (key, n) in [("paint", 4096), ("hits", 2048)] {
            for item in self.meta["hud"][key]
                .as_array()
                .into_iter()
                .flatten()
                .take(n)
            {
                let [x, y, w, h]: [i32; 4] = serde_json::from_value(item["rect"].clone())?;
                let color = match key {
                    "hits" if item["disabled"] == true => [255, 85, 78, 255],
                    "hits" => [70, 248, 255, 255],
                    _ => match item["kind"].as_str() {
                        Some("image") => [162, 120, 255, 255],
                        Some("text") => [255, 214, 88, 255],
                        _ => [102, 184, 96, 255],
                    },
                };
                outline(
                    &mut img,
                    [
                        ox + sx * x as f32,
                        oy + sy * y as f32,
                        sx * w as f32,
                        sy * h as f32,
                    ],
                    color,
                );
            }
        }
        Ok(DynamicImage::ImageRgba8(img))
    }
}
