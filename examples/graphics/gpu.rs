use ::wgpu;
use blit::LogicalRect;
use blit_gui::Paint;
use blit_wgpu::{PrepareContext, Render, RenderContext, Renderer};
use bytemuck::{Pod, Zeroable};

use super::*;

#[derive(Default)]
pub struct View {
    dock: dock::Dock,
    knot: knot::View,
    tiles: tiles::View,
}

impl View {
    pub fn build(&mut self, ui: Ui<'_>) {
        let mut stage = ui.layout(());
        stage.clip_rounded(sz::RADIUS_PANEL);
        stage.insert(Rectangle::new().background(colors::TRACK).radius(sz::RADIUS_PANEL));
        let phase = self.dock.build(
            stage.child().ui(),
            &[("custom shader", 0), (knot::View::TITLE, 1), (tiles::View::TITLE, 2)],
            |_, _| {},
        );
        if self.dock.selected == 0 {
            stage.paint(move |cx, area| cx.platform_mut().paint(area, &Interference { phase }));
        } else {
            match self.dock.selected {
                1 => self.knot.build(stage.child().ui(), phase),
                _ => self.tiles.build(stage.child().ui(), phase),
            }
        }
        stage.insert(
            Rectangle::new()
                .border(Border::new(sz::BORDER, LinearGradient::new(&colors::RIM).angle(90.0)))
                .radius(sz::RADIUS_PANEL),
        );
    }
}

struct Interference {
    phase: f32,
}

impl Paint<Interference> for Renderer {
    fn paint(&mut self, bounds: LogicalRect, signal: &Interference) {
        self.record(bounds)
            .push(signal.phase.to_bits(), |phase, cx| cx.render::<SignalRenderer>(phase));
    }
}

struct SignalRenderer {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Render for SignalRenderer {
    type Input = u32;
    type Prepared = ();

    fn new(cx: &PrepareContext<'_>) -> Self {
        let device = cx.device();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("signal parameters"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("interference study"),
            source: wgpu::ShaderSource::Wgsl([blit_wgpu::SHADER, include_str!("signal.wgsl")].concat().into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("signal pipeline"),
            bind_group_layouts: &[Some(cx.layout()), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("signal pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("signal_quad"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("signal_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: cx.format(),
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("signal parameters"),
            size: size_of::<Parameters>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("signal parameters"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            buffer,
            group,
        }
    }

    fn prepare(&mut self, phase: &u32, cx: &mut PrepareContext<'_>) -> Option<()> {
        cx.queue().write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(&Parameters {
                bounds: [
                    cx.bounds.x as f32,
                    cx.bounds.y as f32,
                    cx.bounds.width as f32,
                    cx.bounds.height as f32,
                ],
                phase: f32::from_bits(*phase),
                clip: cx.clip,
                padding: [0; 2],
            }),
        );
        Some(())
    }

    fn render(&mut self, _: &[()], cx: &mut RenderContext<'_>) {
        let pass = cx.pass();
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        pass.draw(0..4, 0..1);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Parameters {
    bounds: [f32; 4],
    phase: f32,
    clip: u32,
    padding: [u32; 2],
}
