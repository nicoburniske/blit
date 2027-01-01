use std::rc::Rc;

use blit::{Content, Size, Ui};

use crate::Platform;

blit::builder! {
    /// Kitty image placed in a cell area
    #[derive(Clone, Debug, PartialEq)]
    pub struct Image {
        new(#[into] image: ImageHandle),
        #[into]
        intrinsic: Option<Size<i32>> = None,
        fit: ImageFit = ImageFit::Fill,
    }
}

impl<C> Content<C> for Image
where
    C: blit::Context<Scalar = i32, Platform = Platform>,
{
    fn insert(self, ui: &mut Ui<'_, C>) {
        let pixels = self.image.size();
        let intrinsic = self.intrinsic;
        let fit = self.fit;
        ui.measure(move |cx, max| {
            let cell = cx.platform_mut().renderer.cell_size();
            let width = f64::from(pixels.width) / f64::from(cell.width);
            let height = f64::from(pixels.height) / f64::from(cell.height);
            let mut size =
                intrinsic.unwrap_or(Size::new((width.round() as i32).max(1), (height.round() as i32).max(1)));
            if fit == ImageFit::Contain {
                let bound_w = max.width.map_or(size.width, |limit| size.width.min(limit));
                let bound_h = max.height.map_or(size.height, |limit| size.height.min(limit));
                let scale = (f64::from(bound_w) / width).min(f64::from(bound_h) / height);
                if scale <= 0.0 {
                    return blit::Intrinsic::exact(Size::ZERO);
                }
                size = Size::new(
                    ((width * scale).round() as i32).max(1),
                    ((height * scale).round() as i32).max(1),
                );
            }
            blit::Intrinsic::natural(size)
        });
        ui.paint(move |cx, area| cx.platform_mut().renderer.paint_image(area, &self));
    }
}

#[derive(Clone, Debug)]
pub struct ImageHandle(Rc<ImageInner>);

impl PartialEq for ImageHandle {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl From<&ImageHandle> for ImageHandle {
    fn from(image: &ImageHandle) -> Self {
        image.clone()
    }
}

impl ImageHandle {
    #[doc(hidden)]
    pub fn new(id: ImageId, size: Size<u32>) -> Self {
        Self(Rc::new(ImageInner { id, size }))
    }

    pub fn id(&self) -> ImageId {
        self.0.id
    }

    pub fn size(&self) -> Size<u32> {
        self.0.size
    }

    #[doc(hidden)]
    pub fn is_uniquely_owned(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }
}

#[derive(Debug, PartialEq)]
pub struct ImageData {
    pub pixels: ImagePixels,
    pub size: Size<u32>,
    pub format: ImageFormat,
}

impl ImageData {
    pub fn new(pixels: ImagePixels, format: ImageFormat, width: u32, height: u32) -> Self {
        Self {
            pixels,
            size: Size { width, height },
            format,
        }
    }

    pub fn validate(&self) {
        assert!(self.size.width > 0 && self.size.height > 0);
        let len = (self.size.width as usize)
            .checked_mul(self.size.height as usize)
            .and_then(|pixels| pixels.checked_mul(self.format.bytes_per_pixel()))
            .expect("image data is too large");
        assert_eq!(len, self.pixels.bytes().len());
    }
}

#[derive(Debug, PartialEq)]
pub enum ImagePixels {
    Static(&'static [u8]),
    Owned(Box<[u8]>),
}

impl ImagePixels {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Static(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Rgb8,
    Rgba8,
}

impl ImageFormat {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb8 => 3,
            Self::Rgba8 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFit {
    #[default]
    Fill,
    Contain,
}

pub type ImageId = u64;

#[derive(Debug)]
struct ImageInner {
    id: ImageId,
    size: Size<u32>,
}
