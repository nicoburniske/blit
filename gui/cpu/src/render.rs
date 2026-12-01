use alloc::vec::Vec;
use core::ptr::NonNull;

use blit::{FrameStore, LogicalRect, PhysicalRect, ScratchBuffer};
use blit_gui::{
    display_list::{Compare, DisplayList},
    image::{ImageData, ImageHandle},
};
use blit_util::arena::Arena;

pub use crate::raster::{path, rounded, shadow};
use crate::{
    Pixel, PixelBuffer, StoredImage,
    damage::region::Region,
    math,
    raster::{self, image, image_patch},
    strategy::{
        clip::{ClipId, ClipStack},
        command::RasterCommands,
    },
};

/// prepares recorded inputs lazily and renders their visible output
///
/// skips unchanged or hidden pixels
/// external changes require [`crate::Renderer::invalidate_all`]
///
/// ```compile_fail
/// use blit::{LogicalRect, Paint};
/// use blit_cpu::{Renderer, VecBuffer, Xrgb8888};
/// struct Unsupported;
/// fn paint(renderer: &mut Renderer<VecBuffer<Xrgb8888>>) {
///     renderer.paint(LogicalRect::default(), Unsupported);
/// }
/// ```
pub trait Render<P>: Sized + 'static
where
    P: Pixel,
{
    type Input: Compare;
    type Prepared: 'static;

    fn prepare(&mut self, input: &Self::Input, cx: &mut RenderContext<'_, P>) -> Self::Prepared;
    fn render(&mut self, prepared: &Self::Prepared, cx: &mut RenderContext<'_, P>);

    /// declares the source footprint for a framebuffer pass
    fn reads(&self, _: &Self::Input, output: PhysicalRect) -> PhysicalRect {
        output
    }

    /// called after each frame once the renderer has been used
    fn finish_frame(&mut self) {}
}

/// drawing facilities for a recorded input
pub struct DrawContext<'a, P: Pixel> {
    pub scale: f32,
    pub area: LogicalRect,
    pub bounds: PhysicalRect,
    pub(crate) clip: u32,
    pub(crate) offset: u32,
    pub(crate) screen: PhysicalRect,
    pub(crate) clips: &'a ClipStack,
    pub(crate) images: &'a Arena<StoredImage>,
    pub(crate) list: &'a DisplayList,
    pub(crate) commands: &'a mut RasterCommands<P>,
}

impl<P: Pixel> DrawContext<'_, P> {
    pub fn store(&self) -> &FrameStore {
        self.list.store()
    }

    /// queues a draw over the visible spans of this command
    ///
    /// ```
    /// use blit::LogicalRect;
    /// use blit_cpu::{Pixel, PixelBuffer, PremultipliedRgbaColor, Renderer, RenderStrategy};
    /// use blit_gui::{color::Color, damage::DamageTracker};
    ///
    /// fn swatch<B: PixelBuffer, S: RenderStrategy<B>, D: DamageTracker>(
    ///     renderer: &mut Renderer<B, S, D>,
    ///     area: LogicalRect,
    ///     color: Color,
    /// ) {
    ///     renderer.record(area).push(color, |color, cx| {
    ///         cx.rasterize(*color, |color, cx| {
    ///             cx.for_each_span(|span| {
    ///                 B::Pixel::blend_slice(span.pixels, PremultipliedRgbaColor::new(*color, span.coverage));
    ///             });
    ///         });
    ///     });
    /// }
    /// ```
    pub fn rasterize<T, F>(&mut self, value: T, draw: F)
    where
        T: 'static,
        F: Fn(&T, &mut RenderContext<'_, P>) + 'static,
    {
        let call = ErasedCommand {
            renderer: NonNull::dangling(),
            value: self.commands.prepared.push((value, draw)),
            opaque: 0,
            prepare: None,
            render: Some(|_, offset, prepared, cx| {
                // safety: this entry stores the value and callback together
                let (value, draw) = unsafe { prepared.get::<(T, F)>(offset) };
                draw(value, cx);
            }),
            reads: None,
        };
        self.commands.push_custom(call, self.bounds, self.clip);
    }
}

pub struct RenderContext<'a, P> {
    pub scale: f32,
    /// logical layout area of the recorded command
    pub area: LogicalRect,
    /// physical command bounds before clipping
    pub bounds: PhysicalRect,
    pub(crate) clips: &'a ClipStack,
    pub(crate) clip: ClipId,
    pub(crate) screen: PhysicalRect,
    pub(crate) damage_bounds: PhysicalRect,
    pub(crate) list: &'a DisplayList,
    pub(crate) gradients: &'a mut raster::fill::Gradients,
    pub(crate) corners: &'a mut raster::rounded::CornerCache,
    pub(crate) images: &'a mut Arena<StoredImage>,
    pub(crate) source: Option<&'a Surface<P>>,
    pub(crate) scratch: &'a ScratchBuffer,
    pub(crate) target: RenderTarget<'a, P>,
}

impl<'a, P: Pixel> RenderContext<'a, P> {
    /// command bounds within its clip and the screen
    pub fn visible(&self) -> Option<PhysicalRect> {
        self.clips.bounds(self.clip, self.bounds)?.intersection(self.screen)
    }

    /// prepares an image with an explicit logical to physical scale
    pub fn prepare_image(&self, area: LogicalRect, request: &blit_gui::image::Image, scale: f32) -> Option<Image> {
        Image::new(area, request, scale, self.bounds, self.images)
    }

    pub fn store(&self) -> &'a FrameStore {
        self.list.store()
    }

    pub fn create_image(&mut self, data: ImageData) -> ImageHandle {
        let id = self.images.insert_with(|id| StoredImage::new(id.into(), data));
        self.images.get(id).unwrap().handle.clone()
    }

    pub fn source(&self) -> Option<&'a Surface<P>> {
        self.source
    }

    pub fn scratch(&self) -> &'a ScratchBuffer {
        self.scratch
    }

    /// required output rectangles before precise clip coverage
    pub fn output_regions(&self) -> impl Iterator<Item = PhysicalRect> + 'a {
        let (span, pass) = match &self.target {
            RenderTarget::Span { x, y, pixels, .. } => (Some(PhysicalRect::new(*x, *y, pixels.len() as i32, 1)), None),
            RenderTarget::Pass { output, .. } => (None, self.visible().map(|bounds| (*output, bounds))),
        };
        span.into_iter().chain(
            pass.into_iter()
                .flat_map(|(output, bounds)| output.rects().filter_map(move |region| region.intersection(bounds))),
        )
    }

    pub fn for_each_span(&mut self, draw: impl FnMut(Span<'_, P>)) {
        self.for_each_span_in(self.bounds, draw);
    }

    /// visits clipped output spans inside a physical rectangle
    pub fn for_each_span_in(&mut self, area: PhysicalRect, mut draw: impl FnMut(Span<'_, P>)) {
        let Some(area) = area.intersection(self.bounds) else {
            return;
        };
        match &mut self.target {
            RenderTarget::Span { x, y, pixels, coverage } => {
                let Some(bounds) = PhysicalRect::new(*x, *y, pixels.len() as i32, 1).intersection(area) else {
                    return;
                };
                let start = (bounds.x - *x) as usize;
                draw(Span {
                    x: bounds.x,
                    y: *y,
                    pixels: &mut pixels[start..start + bounds.width as usize],
                    coverage: *coverage,
                    list: self.list,
                    images: self.images,
                    gradients: self.gradients,
                });
            }
            RenderTarget::Pass { target, output } => {
                for bounds in output.rects().filter_map(|region| region.intersection(area)) {
                    for y in bounds.y..bounds.y + bounds.height {
                        let clip = self.clips.line(self.clip, y, self.corners);
                        let (full, left, right) = clip.spans(bounds.x..bounds.x + bounds.width);
                        if !full.is_empty() {
                            draw(Span {
                                x: full.start,
                                y,
                                coverage: 255,
                                list: self.list,
                                images: self.images,
                                gradients: self.gradients,
                                pixels: target.write_line(y as usize, full.start as usize..full.end as usize),
                            });
                        }
                        for x in left.chain(right) {
                            let coverage = clip.coverage(x, self.clips, self.corners);
                            if coverage != 0 {
                                draw(Span {
                                    x,
                                    y,
                                    coverage,
                                    list: self.list,
                                    images: self.images,
                                    gradients: self.gradients,
                                    pixels: target.write_line(y as usize, x as usize..x as usize + 1),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}

pub struct Span<'a, P> {
    pub x: i32,
    pub y: i32,
    pub pixels: &'a mut [P],
    /// clip coverage to apply when blending pixels
    pub coverage: u8,
    pub(crate) list: &'a DisplayList,
    pub(crate) images: &'a Arena<StoredImage>,
    pub(crate) gradients: &'a raster::fill::Gradients,
}

impl<'a, P> Span<'a, P> {
    pub fn store(&self) -> &'a FrameStore {
        self.list.store()
    }

    pub fn image(&self, image: &ImageHandle) -> Option<&'a ImageData> {
        self.images.get(image.id().into()).map(|image| &image.data)
    }
}

pub struct Surface<P> {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bounds: PhysicalRect,
    pub(crate) pixels: Vec<P>,
    pub(crate) valid: Region,
}

impl<P> Surface<P> {
    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn row(&self, y: usize, range: core::ops::Range<usize>) -> &[P] {
        if range.is_empty() {
            return &[];
        }
        let start = (y - self.bounds.y as usize) * self.bounds.width as usize + range.start - self.bounds.x as usize;
        &self.pixels[start..start + range.len()]
    }
}

/// prepared image patches that retain their source image
pub struct Image {
    image: ImageHandle,
    patches: [Option<(image_patch::Prepared, PhysicalRect)>; 9],
}

impl Image {
    pub(crate) fn new(
        area: LogicalRect,
        request: &blit_gui::image::Image,
        scale: f32,
        bounds: PhysicalRect,
        images: &Arena<StoredImage>,
    ) -> Option<Self> {
        let texture = images.get(request.image.id().into())?;
        let mut patches = [None; 9];
        let mut count = 0;
        image::prepare(area, request, bounds, scale, |image, bounds| {
            patches[count] = Some((image, bounds));
            count += 1;
        });
        (count != 0).then(|| Self {
            image: texture.handle.clone(),
            patches,
        })
    }

    #[inline]
    pub fn render<P: Pixel>(&self, span: &mut Span<'_, P>) {
        let texture = span.images.get(self.image.id().into()).unwrap();
        let row = PhysicalRect::new(span.x, span.y, span.pixels.len() as i32, 1);
        for (image, bounds) in self.patches.iter().flatten() {
            if span.y < bounds.y || span.y >= bounds.y + bounds.height {
                continue;
            }
            let Some(clip) = bounds.intersection(row) else {
                continue;
            };
            let covered;
            let image = if span.coverage == 255 {
                image
            } else {
                covered = {
                    let mut image = *image;
                    image.opacity = math::mul_255(image.opacity, span.coverage);
                    image
                };
                &covered
            };
            image.draw_line(span.pixels, &texture.data, &texture.alpha_rows, clip, span.x, span.y);
        }
    }
}

pub(crate) enum RenderTarget<'a, P> {
    Span {
        x: i32,
        y: i32,
        pixels: &'a mut [P],
        coverage: u8,
    },
    Pass {
        target: &'a mut dyn PixelBuffer<Pixel = P>,
        output: &'a Region,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct ErasedCommand<P> {
    pub renderer: NonNull<()>,
    pub value: u32,
    pub opaque: u32,
    pub prepare: Option<fn(NonNull<()>, u32, &mut FrameStore, &mut RenderContext<'_, P>) -> u32>,
    pub render: Option<fn(NonNull<()>, u32, &FrameStore, &mut RenderContext<'_, P>)>,
    pub reads: Option<fn(NonNull<()>, u32, &DisplayList, PhysicalRect) -> PhysicalRect>,
}

impl<P> ErasedCommand<P> {
    #[inline(always)]
    pub fn prepare(&mut self, prepared: &mut FrameStore, cx: &mut RenderContext<'_, P>) {
        if let Some(prepare) = self.prepare {
            self.value = prepare(self.renderer, self.value, prepared, cx);
            self.prepare = None;
        }
    }

    pub fn render(&mut self, prepared: &mut FrameStore, cx: &mut RenderContext<'_, P>) {
        self.prepare(prepared, cx);
        if let Some(render) = self.render {
            render(self.renderer, self.value, prepared, cx);
        }
    }

    pub fn reads(&self, list: &DisplayList, output: PhysicalRect) -> PhysicalRect {
        (self.reads.unwrap())(self.renderer, self.value, list, output)
    }
}

pub(crate) type Replay<P> = fn(usize, &mut DrawContext<'_, P>);
