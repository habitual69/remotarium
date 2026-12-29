//! Photos, films and pages on the graphics chip.
//!
//! egui sends new pictures together with new letters and icons. The driver of Intel's Iris Xe
//! then mixes them up: colors of a film stay as blocks around the icons. These here are sent
//! on their own.
use eframe::{
    egui::{ColorImage, Context, Id, TextureHandle, TextureId, TextureOptions, Vec2, vec2},
    egui_wgpu::{RenderState, wgpu},
};
use std::sync::Arc;

#[derive(Clone)]
pub struct Canvas(Arc<Kind>);

enum Kind {
    Own(Own),
    /// Where nothing is known about the graphics chip, such as in tests.
    Shared(TextureHandle),
}

struct Own {
    gpu: RenderState,
    texture: wgpu::Texture,
    id: TextureId,
}

fn gpu() -> Id {
    Id::unique("graphics chip")
}

/// From now on, pictures are sent there on their own.
pub fn install(ctx: &Context, state: Option<&RenderState>) {
    if let Some(s) = state {
        ctx.data_mut(|d| d.insert_temp(gpu(), s.clone()));
    }
}

impl Canvas {
    pub fn new(ctx: &Context, image: ColorImage) -> Self {
        let gpu = ctx.data(|d| d.get_temp::<RenderState>(gpu()));
        let fits = |s: &RenderState| {
            let most = s.device.limits().max_texture_dimension_2d as usize;
            image.resolution().iter().all(|n| (1..=most).contains(n))
        };
        Self(Arc::new(match gpu.filter(fits) {
            Some(gpu) => Kind::Own(Own::new(gpu, &image)),
            None => Kind::Shared(ctx.load_texture("preview", image, TextureOptions::LINEAR)),
        }))
    }

    /// Shows another picture, such as the next one of a film.
    pub fn set(&mut self, ctx: &Context, image: ColorImage) {
        match &*self.0 {
            Kind::Own(o) if self.resolution() == image.resolution() => o.send(&image),
            _ => *self = Self::new(ctx, image),
        }
    }

    pub fn id(&self) -> TextureId {
        match &*self.0 {
            Kind::Own(o) => o.id,
            Kind::Shared(t) => t.id(),
        }
    }

    pub fn resolution(&self) -> [usize; 2] {
        match &*self.0 {
            Kind::Own(o) => [o.texture.width() as usize, o.texture.height() as usize],
            Kind::Shared(t) => t.resolution(),
        }
    }

    pub fn resolution_vec2(&self) -> Vec2 {
        let [w, h] = self.resolution();
        vec2(w as f32, h as f32)
    }
}

impl Own {
    fn new(gpu: RenderState, image: &ColorImage) -> Self {
        // The same as egui's own.
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview"),
            size: extent(image),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let filter = wgpu::FilterMode::Linear;
        let id = gpu
            .renderer
            .write()
            .register_native_texture(&gpu.device, &view, filter);
        let own = Self { gpu, texture, id };
        own.send(image);
        own
    }

    fn send(&self, image: &ColorImage) {
        let size = extent(image);
        self.gpu.queue.write_texture(
            self.texture.as_image_copy(),
            image.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * size.width),
                rows_per_image: None,
            },
            size,
        );
        // This keeps it apart from what egui sends.
        self.gpu.queue.submit([]);
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        self.gpu.renderer.write().free_texture(&self.id);
    }
}

fn extent(image: &ColorImage) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: image.resolution()[0] as u32,
        height: image.resolution()[1] as u32,
        depth_or_array_layers: 1,
    }
}
