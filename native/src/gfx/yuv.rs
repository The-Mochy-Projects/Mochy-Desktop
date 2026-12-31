// converts decoded yuv video pictures into rgba images on the gpu, so a playing music video
// doesn't spend cpu time on a per-pixel color conversion and scale for every frame

use super::{Gpu, LAYER_FORMAT};

// the three 8-bit planes of one decoded picture, each row-major with no padding
pub struct YuvPlanes<'a> {
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub y: &'a [u8],
    pub u: &'a [u8],
    pub v: &'a [u8],
}

impl YuvPlanes<'_> {
    fn is_whole(&self) -> bool {
        let luma = self.width as usize * self.height as usize;
        let chroma = self.chroma_width as usize * self.chroma_height as usize;
        luma > 0 && chroma > 0 && self.y.len() >= luma && self.u.len() >= chroma && self.v.len() >= chroma
    }
}

struct PlaneTextures {
    size: (u32, u32, u32, u32),
    y: wgpu::Texture,
    u: wgpu::Texture,
    v: wgpu::Texture,
    bind: wgpu::BindGroup,
}

pub(crate) struct YuvConverter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    crop: wgpu::Buffer,
    planes: Option<PlaneTextures>,
}

impl YuvConverter {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("yuv"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                texture(1),
                texture(2),
                texture(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("yuv"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("yuv"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/yuv.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("yuv"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: LAYER_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("yuv"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let crop = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("yuv crop"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, layout, sampler, crop, planes: None }
    }

    // draws planes into target, which must be dst_w by dst_h and allow rendering, filling it from
    // the middle of the picture; false when the planes are short
    pub(crate) fn convert(&mut self, gpu: &Gpu, target: &wgpu::TextureView, dst_w: u32, dst_h: u32, planes: &YuvPlanes) -> bool {
        if !planes.is_whole() || dst_w == 0 || dst_h == 0 {
            return false;
        }
        let size = (planes.width, planes.height, planes.chroma_width, planes.chroma_height);
        if self.planes.as_ref().is_none_or(|p| p.size != size) {
            self.planes = Some(self.make_planes(gpu, size));
        }
        let Some(textures) = self.planes.as_ref() else { return false };
        write_plane(gpu, &textures.y, planes.width, planes.height, planes.y);
        write_plane(gpu, &textures.u, planes.chroma_width, planes.chroma_height, planes.u);
        write_plane(gpu, &textures.v, planes.chroma_width, planes.chroma_height, planes.v);
        let rect = cover_crop(planes.width, planes.height, dst_w, dst_h);
        let bytes: Vec<u8> = rect.iter().flat_map(|f| f.to_le_bytes()).collect();
        gpu.queue.write_buffer(&self.crop, 0, &bytes);

        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("yuv") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("yuv"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &textures.bind, &[]);
            pass.draw(0..4, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        true
    }

    fn make_planes(&self, gpu: &Gpu, size: (u32, u32, u32, u32)) -> PlaneTextures {
        let plane = |w: u32, h: u32| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("yuv plane"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (y, u, v) = (plane(size.0, size.1), plane(size.2, size.3), plane(size.2, size.3));
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let (yv, uv, vv) = (view(&y), view(&u), view(&v));
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("yuv"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.crop.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&yv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&uv) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&vv) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        PlaneTextures { size, y, u, v, bind }
    }
}

fn write_plane(gpu: &Gpu, texture: &wgpu::Texture, w: u32, h: u32, data: &[u8]) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &data[..(w * h) as usize],
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
}

// the part of a src picture, as x y w h in 0..1, that fills a dst-shaped target from the middle,
// the same crop the cpu conversion takes
pub(crate) fn cover_crop(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> [f32; 4] {
    let src_aspect = src_w as f64 / src_h as f64;
    let dst_aspect = dst_w as f64 / dst_h as f64;
    if src_aspect > dst_aspect {
        let w = dst_aspect / src_aspect;
        [((1.0 - w) * 0.5) as f32, 0.0, w as f32, 1.0]
    } else {
        let h = src_aspect / dst_aspect;
        [0.0, ((1.0 - h) * 0.5) as f32, 1.0, h as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crops_the_middle_of_the_picture_to_the_target_aspect() {
        assert_eq!(cover_crop(1280, 720, 768, 768), [0.21875, 0.0, 0.5625, 1.0]);
        assert_eq!(cover_crop(720, 1280, 512, 512), [0.0, 0.21875, 1.0, 0.5625]);
        assert_eq!(cover_crop(512, 512, 512, 512), [0.0, 0.0, 1.0, 1.0]);
    }
}
