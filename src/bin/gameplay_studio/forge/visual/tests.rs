use super::*;
use image::{ImageBuffer, Luma, Rgb};

fn png(img: &DynamicImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn capture(root: &Path, id: &str, k: u8) -> Result<()> {
    let dir = root.join(id);
    fs::create_dir(&dir)?;
    let temp = tempfile::tempdir_in(root)?;
    let write =
        |dir: &Path, key: &str, data: &[u8]| put_file(dir, Path::new(&path_name(3, key)), data);
    let mut meta = json!({
        "version":1,"frame":3,"geometry":{"size":[3,2],"origin":[2,1],"uiScale":[1.,1.],"tactical":[0,0,3,2]},
        "layers":{},"owners":[{"index":1,"display":"18446744073709551615","type":"TEST"}],
        "hud":{"hits":[{"id":"start","rect":[1,1,1,1],"disabled":false}],"paint":[]}
    });
    let mut final_img = RgbaImage::from_pixel(6, 4, Rgba([3, 2, 1, 255]));
    final_img.put_pixel(3, 2, Rgba([9 + k, 4, 2, 255]));
    let final_png = png(&DynamicImage::ImageRgba8(final_img))?;
    write(temp.path(), "final", &final_png)?;
    write(&dir, "final", &final_png)?;
    for &(layer, encoding) in LAYERS {
        let img = match layer {
            "objects" | "shadows" | "bodies" => {
                DynamicImage::ImageRgb8(ImageBuffer::from_fn(3, 2, |x, y| {
                    Rgb([u8::from(x == 1 && y == 1), 0, 0])
                }))
            }
            "depth" => DynamicImage::ImageLuma16(ImageBuffer::from_pixel(
                3,
                2,
                Luma([32_769 + u16::from(k)]),
            )),
            "surface" => {
                DynamicImage::ImageRgba8(RgbaImage::from_pixel(3, 2, Rgba([113, 1, 128, 0])))
            }
            "water" => {
                DynamicImage::ImageRgba8(RgbaImage::from_pixel(3, 2, Rgba([223, 75, 128, 255])))
            }
            "beam" => DynamicImage::ImageRgba16(ImageBuffer::from_pixel(
                3,
                2,
                Rgba([0x3c00, 0, 0, 0x3c00]),
            )),
            "glow" | "emission" | "spill" => DynamicImage::ImageRgba16(ImageBuffer::from_pixel(
                if layer == "spill" { 1 } else { 2 },
                1,
                Rgba([0x3c00, 0x0001, 0x4000, 0xc000]),
            )),
            _ => DynamicImage::ImageRgba8(RgbaImage::from_pixel(3, 2, Rgba([3, 2, 1, 255]))),
        };
        let bytes = png(&img)?;
        meta["layers"][layer] = json!({"width":img.width(),"height":img.height(),"encoding":encoding,"sha256":sha256_hex(&bytes)});
        write(temp.path(), layer, &bytes)?;
    }
    write(temp.path(), "meta", &serde_json::to_vec(&meta)?)?;
    let screen = presented(&final_png)?;
    let visual = collect(temp.path(), &dir, 3, &screen)?;
    let report = json!({"captures":[{"frame":3,"captured":true,"visual":visual,"width":6,"height":4,"sha256":screen["sha256"]}]});
    put_file(
        &dir,
        Path::new("report.json"),
        &serde_json::to_vec(&report)?,
    )?;
    Ok(())
}

#[test]
fn visual_native_words_geometry_pick_and_isolation() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    capture(root, "Trial-a", 0)?;
    let query = json!({"trial":"Trial-a","frame":3,"point":[3,2],"entity":1});
    let a = inspect(root, &query)?;
    let p = &a["pixel"];
    assert_eq!(p["composition"], json!([1, 1]));
    assert_eq!(p["objects"]["display"], "18446744073709551615");
    assert_eq!(p["shadows"]["index"], 1);
    assert_eq!(p["bodies"]["index"], 1);
    assert_eq!(p["overlaid"], false);
    assert_eq!(p["beam"]["linear"], json!([1., 0., 0., 1.]));
    assert_eq!(p["depth"], 32769);
    assert_eq!(p["surface"]["normal"], json!([0., 0., 1.]));
    assert_eq!(p["water"]["class"], "shore");
    assert_eq!(p["glow"]["texel"], json!([1, 0]));
    assert_eq!(p["glow"]["linear"], json!([1., 1. / 16777216., 2., -2.]));
    assert_eq!(p["uiDelta"], json!([6, 2, 1]));
    assert_eq!(p["widgets"][0]["id"], "start");
    assert_eq!(a["rect"], json!([3, 2, 1, 1]));
    assert_eq!(a["visiblePixels"], 1);
    assert_eq!(inspect(root, &query)?["preview"], a["preview"]);
    let read = |name: &str| inspect(root, &json!({"trial":"Trial-a","frame":3,"layer":name}));
    let overlay = image::open(field(&read("uiBounds")?, "preview")?)?;
    assert_eq!(overlay.get_pixel(3, 2).0, [70, 248, 255, 255]);
    for name in [
        "ground",
        "depth",
        "surface",
        "emission",
        "receiver",
        "glow",
        "water",
        "objects",
        "shadows",
        "lightDelta",
        "uiDelta",
    ] {
        assert!(Path::new(field(&read(name)?, "preview")?).is_file());
    }
    Ok(())
}

#[test]
fn visual_diff_and_rejection_of_invalid_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    capture(root, "Trial-a", 0)?;
    capture(root, "Trial-b", 3)?;
    let mut p = json!({"trial":"Trial-a","other":"Trial-b","frame":3});
    let v = compare(root, &p)?;
    assert_eq!(v["changed"], 1);
    assert_eq!(v["bounds"], json!([3, 2, 1, 1]));
    p["tolerance"] = json!(3);
    let v = compare(root, &p)?;
    assert_eq!(v["withinTolerance"], true);
    assert_eq!(v["rawChanged"], 1);
    let depth = compare(
        root,
        &json!({"trial":"Trial-a","other":"Trial-b","frame":3,"layer":"depth"}),
    )?;
    assert_eq!(depth["changed"], 6);
    assert_eq!(depth["rawChanged"], 6);
    let basic = json!({"trial":"Trial-a","frame":3});
    for (k, v) in [
        ("trial", json!("Trial-../other")),
        ("point", json!([6, 2])),
        ("point", json!([1.5, 0])),
        ("rect", json!([1, 1, 4294967295u32, 1])),
        ("layer", json!("../report")),
        ("entity", json!(9)),
    ] {
        let mut request = basic.clone();
        request[k] = v;
        assert!(inspect(root, &request).is_err());
    }
    fs::write(root.join("Trial-a").join(path_name(3, "final")), b"invalid")?;
    assert!(inspect(root, &basic).is_err());
    assert!(checked_size(u32::MAX, 1).is_err());
    assert!(checked_size(4096, 4096).is_err());
    Ok(())
}

#[test]
fn report_requires_the_declared_capture_and_exact_screen() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    capture(root, "Trial-a", 0)?;
    capture(root, "Trial-b", 4)?;
    let folder = root.join("Trial-a");
    let query = json!({"trial":"Trial-a","frame":3,"layer":"final"});
    let other = json!({"trial":"Trial-a","frame":3,"other":"Trial-b"});
    let path = folder.join("report.json");
    let mut report: Value = serde_json::from_slice(&fs::read(&path)?)?;
    let meta = folder.join(path_name(3, "meta"));
    let original = fs::read(&meta)?;
    fs::remove_file(&meta)?;
    assert!(inspect(root, &query).is_err());
    assert!(compare(root, &other).is_err());
    fs::write(&meta, &original)?;
    report["captures"][0]["visual"]["manifestSha256"] = Value::Null;
    fs::write(&path, serde_json::to_vec(&report)?)?;
    assert!(inspect(root, &query).is_err());
    report["captures"][0]["visual"] = Value::Null;
    fs::write(&path, serde_json::to_vec(&report)?)?;
    assert!(inspect(root, &query).is_err());
    fs::remove_file(&meta)?;
    inspect(root, &query)?;
    compare(root, &other)?;
    // A different, perfectly decodable PNG of the same size must be rejected.
    let name = path_name(3, "final");
    fs::copy(root.join("Trial-b").join(&name), folder.join(&name))?;
    assert!(inspect(root, &query).is_err());
    assert!(compare(root, &other).is_err());
    Ok(())
}
