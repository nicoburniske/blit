use alloc::vec::Vec;
use core::ops::Range;

use blit::{FrameStore, PhysicalRect, ScratchBuffer};
use blit_gui::display_list::DisplayList;

use super::clip::{ClipId, ClipStack};
use crate::{
    DamageTracker, Pixel, StoredImage,
    damage::region::Region,
    raster::{
        fill::Gradients,
        image_patch, mesh, rectangle,
        rounded::{CornerCache, RoundedLine},
        text::{PreparedText, TextRenderer},
    },
    render::ErasedCommand,
};

pub type CommandId = u32;

pub struct RasterCommands<P> {
    pub scale: f32,
    /// drawable buffer extent for this frame
    pub screen: PhysicalRect,
    pub damage_bounds: PhysicalRect,
    /// display list command being dispatched, set by the dispatch loop in `Renderer::render`
    /// entries pushed during that dispatch record it as their source
    pub source: u32,
    pub metadata: Vec<Metadata>,
    pub custom: Vec<ErasedCommand<P>>,
    pub prepared: FrameStore,
    pub scratch: ScratchBuffer,
    pub range: Range<CommandId>,
    pub gradients: Gradients,
    pub meshes: Vec<mesh::Prepared>,
    pub mesh_count: usize,
    opaque: Region,
}

impl<P> Default for RasterCommands<P> {
    fn default() -> Self {
        Self {
            scale: 1.0,
            screen: PhysicalRect::default(),
            damage_bounds: PhysicalRect::default(),
            source: 0,
            metadata: Vec::new(),
            custom: Vec::new(),
            prepared: FrameStore::default(),
            scratch: ScratchBuffer::default(),
            range: 0..0,
            gradients: Gradients::default(),
            meshes: Vec::new(),
            mesh_count: 0,
            opaque: Region::default(),
        }
    }
}

impl<P: Pixel> RasterCommands<P> {
    pub fn len(&self) -> CommandId {
        CommandId::try_from(self.metadata.len()).expect("too many cpu commands in one frame")
    }

    #[inline(always)]
    pub fn prepare(
        &mut self,
        id: CommandId,
        list: &DisplayList,
        _clips: &ClipStack,
        corners: &mut CornerCache,
        _images: &mut blit_util::arena::Arena<StoredImage>,
        text: &mut TextRenderer,
    ) -> Payload<'_> {
        let command = &mut self.metadata[id as usize];
        if command.kind == Kind::Custom {
            return Payload::Custom;
        }
        if !command.pending {
            return self.get(id);
        }
        let area = list.commands()[command.source as usize].area;
        let value = match command.kind {
            Kind::Rectangle => {
                // safety: rectangle commands store an offset to FrameRectangle in list
                let input = unsafe { list.store().get::<blit_gui::rectangle::FrameRectangle>(command.value) };
                rectangle::Prepared::new(area, &input.view(list), self.scale, &mut self.gradients, corners)
                    .map_or(u32::MAX, |value| self.prepared.push(value))
            }
            Kind::Image => {
                // safety: image commands store (offset, ImagePatch) in self.prepared
                let (offset, patch) =
                    *unsafe { self.prepared.get::<(u32, blit_gui::image::ImagePatch)>(command.value) };
                // safety: recording stores this offset as image data
                let image = unsafe { list.store().get::<blit_gui::image::Image>(offset) };
                image_patch::Prepared::new(image, patch, self.scale).map_or(u32::MAX, |value| self.prepared.push(value))
            }
            Kind::Text => {
                // safety: text commands store an offset to FrameText in list
                let input = unsafe { list.store().get::<blit_gui::text::FrameText>(command.value) };
                let (prepared, bounds) = text.prepare(area, input, list, self.scale);
                command.bounds = bounds.intersection(command.bounds).unwrap_or_default();
                self.prepared.push(prepared)
            }
            _ => command.value,
        };
        command.pending = false;
        if value == u32::MAX {
            command.kind = Kind::Empty;
        } else {
            command.value = value;
        }
        self.get(id)
    }

    #[inline(always)]
    pub fn get(&self, id: CommandId) -> Payload<'_> {
        let metadata = &self.metadata[id as usize];
        if metadata.pending {
            Payload::Pending
        } else {
            match metadata.kind {
                Kind::Empty => Payload::Empty,
                Kind::Clear => Payload::Clear,
                // safety: each kind stores its concrete prepared type in self.prepared
                Kind::Rectangle => Payload::Rectangle(unsafe { self.prepared.get(metadata.value) }),
                Kind::Image => Payload::Image(unsafe { self.prepared.get(metadata.value) }),
                Kind::Text => Payload::Text(unsafe { self.prepared.get(metadata.value) }),
                Kind::Mesh => Payload::Mesh(metadata.value),
                Kind::Custom => Payload::Custom,
            }
        }
    }

    pub fn vertical_bounds(&self, id: CommandId) -> Range<i32> {
        let bounds = self.metadata[id as usize].bounds;
        bounds.y..bounds.y.saturating_add(bounds.height)
    }

    pub fn horizontal_bounds(&self, id: CommandId) -> Range<i32> {
        let bounds = self.metadata[id as usize].bounds;
        bounds.x..bounds.x.saturating_add(bounds.width)
    }

    pub fn bounds(&self, id: CommandId) -> PhysicalRect {
        self.metadata[id as usize].bounds
    }

    pub fn clip(&self, id: CommandId) -> ClipId {
        self.metadata[id as usize].clip
    }

    pub fn opaque_bounds(&self, id: CommandId, list: &DisplayList) -> Option<PhysicalRect> {
        let metadata = &self.metadata[id as usize];
        match metadata.coverage {
            Coverage::Full => Some(metadata.bounds),
            Coverage::Rect => {
                // safety: rectangular coverage stores the offset of its recorded PhysicalRect
                let bounds = unsafe {
                    list.store()
                        .get::<PhysicalRect>(self.custom[metadata.value as usize].opaque)
                };
                bounds.intersection(metadata.bounds)
            }
            _ => None,
        }
    }

    /// opaque range on this row and the first row of the next corner zone
    pub fn opaque_span(
        &mut self,
        id: CommandId,
        line: i32,
        limit: i32,
        list: &DisplayList,
        clips: &ClipStack,
        corners: &mut CornerCache,
        images: &mut blit_util::arena::Arena<StoredImage>,
        text: &mut TextRenderer,
    ) -> (Range<i32>, i32) {
        let metadata = &self.metadata[id as usize];
        if metadata.coverage == Coverage::None {
            return (0..0, i32::MAX);
        }
        if let Some(bounds) = self.opaque_bounds(id, list) {
            let end = bounds.y.saturating_add(bounds.height);
            if line < bounds.y {
                return (0..0, bounds.y);
            }
            return if line < end {
                (bounds.x..bounds.x.saturating_add(bounds.width), end)
            } else {
                (0..0, i32::MAX)
            };
        }
        let area = metadata.bounds;
        let bounds = self.horizontal_bounds(id);
        let (span, until) = match self.prepare(id, list, clips, corners, images, text) {
            Payload::Rectangle(rectangle) => (
                rectangle.opaque_span(line, corners),
                RoundedLine::zone_until(rectangle.geometry, rectangle.radii, line),
            ),
            Payload::Image(image) => {
                let (span, until) = images
                    .get(image.image.try_into().ok().unwrap())
                    .and_then(|texture| image.opaque_span(line, limit, area, &texture.data, &texture.alpha_rows))
                    .unwrap_or((0..0, line + 1));
                (Some(span), until)
            }
            _ => return (0..0, i32::MAX),
        };
        let span = span.map_or(0..0, |span| span.start.max(bounds.start)..span.end.min(bounds.end));
        (span, until)
    }

    /// culls covered commands and schedules surviving mesh triangles within one render stage
    pub fn cull(
        &mut self,
        list: &DisplayList,
        clips: &ClipStack,
        damage: &impl DamageTracker,
        screen: PhysicalRect,
        shift: u32,
        ranges: &mut Vec<Range<usize>>,
    ) {
        let mut damage_bounds: Option<PhysicalRect> = None;
        let mut line = screen.y;
        while line < screen.y + screen.height {
            let end = damage.line_ranges(line, screen, ranges);
            for range in ranges.iter() {
                let bounds = PhysicalRect::new(range.start as i32, line, range.len() as i32, end - line);
                damage_bounds = Some(damage_bounds.map_or(bounds, |previous| previous.union(bounds)));
            }
            line = end;
        }
        self.damage_bounds = damage_bounds.unwrap_or_default();
        self.opaque.reset(screen, shift);
        let size = 1usize << shift;
        for id in self.range.clone().rev() {
            let metadata = &self.metadata[id as usize];
            if !damage.intersects(metadata.bounds, metadata.clip) {
                continue;
            }
            let mut bounds = metadata.bounds.intersection(screen);
            let mut opaque = self.opaque_bounds(id, list).and_then(|area| area.intersection(screen));
            if metadata.clip != 0 {
                let clip = &clips.nodes[metadata.clip as usize - 1];
                bounds = bounds.and_then(|bounds| bounds.intersection(clip.bounds));
                opaque = if clip.rectangular {
                    opaque.and_then(|bounds| bounds.intersection(clip.bounds))
                } else {
                    None
                };
            }
            let Some(bounds) = bounds.filter(|bounds| !self.opaque.contains(*bounds)) else {
                self.metadata[id as usize].bounds = PhysicalRect::default();
                continue;
            };
            if let Some(opaque) = opaque
                && id > self.range.start
            {
                // only whole cells are opaque and screen edge cells may be smaller
                let left = (opaque.x as usize).div_ceil(size) * size;
                let top = (opaque.y as usize).div_ceil(size) * size;
                let right = (opaque.x + opaque.width) as usize;
                let bottom = (opaque.y + opaque.height) as usize;
                let right = if right == screen.width as usize {
                    right
                } else {
                    right & !(size - 1)
                };
                let bottom = if bottom == screen.height as usize {
                    bottom
                } else {
                    bottom & !(size - 1)
                };
                if left < right && top < bottom {
                    self.opaque.add(PhysicalRect::new(
                        left as i32,
                        top as i32,
                        (right - left) as i32,
                        (bottom - top) as i32,
                    ));
                    if self.opaque.contains(self.damage_bounds) {
                        for metadata in &mut self.metadata[self.range.start as usize..id as usize] {
                            metadata.bounds = PhysicalRect::default();
                        }
                        break;
                    }
                }
            }
            let Payload::Mesh(index) = self.get(id) else {
                continue;
            };
            let index = index as usize;
            let clip = self.metadata[id as usize].clip;
            let mesh = &mut self.meshes[index];
            // safety: mesh recording stores an offset to blit_gui::mesh::FrameMesh in this list
            let source = unsafe { list.store().get::<blit_gui::mesh::FrameMesh>(mesh.source) };
            let view = source.view(list);
            for (triangle_index, indices) in view.indices.as_chunks::<3>().0.iter().enumerate() {
                let points = indices.map(|vertex_index| {
                    let position = view.vertices[vertex_index as usize].position;
                    [position.x * self.scale, position.y * self.scale]
                });
                let Some(bounds) = crate::raster::triangle::bounds(points).intersection(bounds) else {
                    continue;
                };
                if damage.intersects(bounds, clip) && !self.opaque.contains(bounds) {
                    mesh.starts.push(mesh.triangles.len() as u32);
                    mesh.triangles
                        .push((bounds, mesh::Triangle::Pending(triangle_index as u32)));
                }
            }
            mesh.starts.sort_unstable_by(|left, right| {
                mesh.triangles[*left as usize]
                    .0
                    .y
                    .cmp(&mesh.triangles[*right as usize].0.y)
                    .then(left.cmp(right))
            });
            if mesh.triangles.is_empty() {
                self.metadata[id as usize].bounds = PhysicalRect::default();
            }
        }
    }

    pub fn clear(&mut self) {
        self.scratch.reset();
        self.metadata.clear();
        self.custom.clear();
        self.prepared.clear();
        self.range = 0..0;
        self.gradients.entries.clear();
        self.gradients.stops.clear();
        self.gradients.ramps.clear();
        for mesh in &mut self.meshes[..self.mesh_count] {
            mesh.clear();
        }
        self.mesh_count = 0;
    }

    #[inline(always)]
    pub fn push_builtin(
        &mut self,
        bounds: PhysicalRect,
        clip: ClipId,
        kind: Kind,
        value: u32,
        pending: bool,
    ) -> &mut Metadata {
        self.metadata.push(Metadata {
            bounds,
            clip,
            value,
            source: self.source,
            coverage: Coverage::None,
            kind,
            pending,
        });
        self.metadata.last_mut().unwrap()
    }

    #[inline(always)]
    pub fn push_custom(&mut self, input: ErasedCommand<P>, bounds: PhysicalRect, clip: ClipId) -> &mut Metadata {
        let index = u32::try_from(self.custom.len()).expect("too many custom commands in one frame");
        self.custom.push(input);
        self.push_builtin(bounds, clip, Kind::Custom, index, false)
    }
}

pub enum Payload<'a> {
    Pending,
    Empty,
    Clear,
    Rectangle(&'a rectangle::Prepared),
    Image(&'a image_patch::Prepared),
    Text(&'a PreparedText),
    Mesh(u32),
    Custom,
}

pub struct Metadata {
    pub bounds: PhysicalRect,
    pub clip: ClipId,
    pub value: u32,
    /// display list command that produced this entry
    pub source: u32,
    pub coverage: Coverage,
    pub kind: Kind,
    pub pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Empty,
    Clear,
    Rectangle,
    Image,
    Text,
    Mesh,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Coverage {
    None,
    Full,
    Rounded,
    PartialImage,
    Rect,
}
