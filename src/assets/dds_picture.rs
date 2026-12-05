//! Top-level RGBA pixels of a single-surface DDS picture.

use anyhow::{Context, Result, ensure};

use super::picture_file::check_picture_storage;

pub(crate) struct DdsPicture<'a>(dds::Decoder<&'a [u8]>);

impl<'a> DdsPicture<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Result<Self> {
        let decoder = dds::Decoder::new(bytes)?;
        ensure!(
            decoder.layout().is_texture(),
            "a DDS picture must be a single 2D texture"
        );
        Ok(Self(decoder))
    }

    pub(crate) fn size(&self) -> [u32; 2] {
        let size = self.0.main_size();
        [size.width, size.height]
    }

    pub(crate) fn rgba(mut self) -> Result<Vec<u8>> {
        let size = self.0.main_size();
        let bytes = size.pixels().saturating_mul(4);
        check_picture_storage(bytes)?;
        let mut rgba = vec![0; bytes as usize];
        let view = dds::ImageViewMut::new(&mut rgba, size, dds::ColorFormat::RGBA_U8)
            .context("invalid DDS pixel buffer")?;
        self.0.read_surface(view)?;
        Ok(rgba)
    }
}
