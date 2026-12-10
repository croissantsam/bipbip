//! The Metal implementation, behind the `metal` feature.
//!
//! One pipeline state draws solid rectangles as two triangles per rect: the
//! vertex shader takes the rect's corners in normalised device coordinates and
//! a colour, the fragment shader returns that colour. The canvas starts white,
//! as the software reference does, so an opaque rect paints the same bytes.
//!
//! Everything else is refused by [`super::Backend::render`] before a command
//! buffer exists. The alternative — drawing what this pipeline can and leaving
//! the rest blank — would produce a frame that looks finished and is wrong.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{ns_string, NSError, NSString};
use objc2_metal::{
    MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLCompileOptions, MTLDevice, MTLLibrary,
    MTLPixelFormat,
    MTLPrimitiveType, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLRenderPipelineDescriptor,
    MTLRenderPipelineState, MTLResourceOptions, MTLStorageMode, MTLTexture, MTLTextureDescriptor,
    MTLTextureUsage, MTLClearColor, MTLLoadAction, MTLStoreAction,
};

use swiftforge_display::{DisplayItem, DisplayList, Paint};

use super::{Backend, Error};

/// Solid rectangles only. The tests compare this with `swiftforge-render`.
pub struct MetalBackend {
    device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

/// The system's default Metal device, or `None` where there is none (a Mac
/// without Metal support, or a process without GPU access).
pub fn device() -> Option<Retained<ProtocolObject<dyn MTLDevice>>> {
    objc2_metal::MTLCreateSystemDefaultDevice()
}

/// The shader source. Compiled at runtime: the build does not depend on the
/// Metal toolchain being installed, which keeps `cargo test` honest on a
/// machine that has the framework but not the SDK's compiler.
const SHADER: &str = r#"
#include <metal_stdlib>
using namespace metal;

struct VertexOut {
    float4 position [[position]];
    float4 color;
};

vertex VertexOut vs(uint vertex_id [[vertex_id]],
                    const device float2 *corners [[buffer(0)]],
                    constant float4 &color [[buffer(1)]]) {
    VertexOut out;
    float2 corner = corners[vertex_id];
    out.position = float4(corner, 0.0, 1.0);
    out.color = color;
    return out;
}

fragment float4 fs(VertexOut in [[stage_in]]) {
    return in.color;
}
"#;

impl MetalBackend {
    /// Build the device, queue and pipeline. `Err(Unavailable)` when there is no
    /// device; `Err(Gpu)` when the shader or the pipeline does not build.
    pub fn new() -> Result<Self, Error> {
        let device = device().ok_or(Error::Unavailable)?;
        let queue = device.newCommandQueue().ok_or(Error::Unavailable)?;
        let library = unsafe { compile(&device)? };
        let vertex = library
            .newFunctionWithName(ns_string!("vs"))
            .ok_or_else(|| Error::Gpu("the shader has no `vs` function".to_string()))?;
        let fragment = library
            .newFunctionWithName(ns_string!("fs"))
            .ok_or_else(|| Error::Gpu("the shader has no `fs` function".to_string()))?;
        unsafe {
            let descriptor = MTLRenderPipelineDescriptor::new();
            descriptor.setVertexFunction(Some(&vertex));
            descriptor.setFragmentFunction(Some(&fragment));
            descriptor
                .colorAttachments()
                .objectAtIndexedSubscript(0)
                .setPixelFormat(MTLPixelFormat::RGBA8Unorm);
            let pipeline = device
                .newRenderPipelineStateWithDescriptor_error(&descriptor)
                .map_err(|e| Error::Gpu(describe(&e)))?;
            Ok(MetalBackend { device: device.clone(), queue, pipeline })
        }
    }

    /// One opaque, square solid rectangle, in device pixels.
    fn draw_rect(
        &self,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        rect: (f32, f32, f32, f32),
        color: (u8, u8, u8),
        width: u32,
        height: u32,
    ) {
        let (x, y, w, h) = rect;
        let (w, h) = (width as f32, height as f32);
        // Top-left origin in pixels to Metal's normalised device coordinates.
        let ndc = |px: f32, py: f32| [2.0 * px / w - 1.0, 1.0 - 2.0 * py / h];
        let corners: [[f32; 2]; 6] = [
            ndc(x, y),
            ndc(x + rect.2, y),
            ndc(x, y + rect.3),
            ndc(x + rect.2, y),
            ndc(x + rect.2, y + rect.3),
            ndc(x, y + rect.3),
        ];
        let rgba = [
            color.0 as f32 / 255.0,
            color.1 as f32 / 255.0,
            color.2 as f32 / 255.0,
            1.0,
        ];
        unsafe {
            let Some(vertices) = self.device.newBufferWithBytes_length_options(
                std::ptr::NonNull::new(corners.as_ptr() as *mut std::ffi::c_void)
                    .expect("a stack array is never null"),
                std::mem::size_of_val(&corners),
                MTLResourceOptions::StorageModeShared,
            ) else {
                return;
            };
            let Some(tint) = self.device.newBufferWithBytes_length_options(
                std::ptr::NonNull::new(rgba.as_ptr() as *mut std::ffi::c_void)
                    .expect("a stack array is never null"),
                std::mem::size_of_val(&rgba),
                MTLResourceOptions::StorageModeShared,
            ) else {
                return;
            };
            encoder.setVertexBuffer_offset_atIndex(Some(&vertices), 0, 0);
            encoder.setVertexBuffer_offset_atIndex(Some(&tint), 0, 1);
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 6);
        }
        // Both buffers die with the encoder; Metal keeps them alive until the
        // command buffer completes.
        let _ = (width, height);
    }

    fn encode(
        &self,
        ops: &[(DisplayItem, (f32, f32, f32, f32), (u8, u8, u8))],
        texture: &ProtocolObject<dyn MTLTexture>,
        width: u32,
        height: u32,
    ) -> Result<(), Error> {
        unsafe {
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            let attachment = pass.colorAttachments().objectAtIndexedSubscript(0);
            attachment.setTexture(Some(texture));
            attachment.setLoadAction(MTLLoadAction::Clear);
            attachment.setClearColor(MTLClearColor {
                red: 1.0,
                green: 1.0,
                blue: 1.0,
                alpha: 1.0,
            });
            attachment.setStoreAction(MTLStoreAction::Store);
            let command = self
                .queue
                .commandBuffer()
                .ok_or_else(|| Error::Gpu("no command buffer".to_string()))?;
            let encoder = command
                .renderCommandEncoderWithDescriptor(&pass)
                .ok_or_else(|| Error::Gpu("no render encoder".to_string()))?;
            encoder.setRenderPipelineState(&self.pipeline);
            for (_, rect, color) in ops {
                self.draw_rect(&encoder, *rect, *color, width, height);
            }
            encoder.endEncoding();
            command.commit();
            command.waitUntilCompleted();
        }
        Ok(())
    }
}

impl Backend for MetalBackend {
    fn name(&self) -> &'static str {
        "metal"
    }

    fn render(&mut self, list: &DisplayList, width: u32, height: u32) -> Result<Vec<u8>, Error> {
        // Refuse anything this pipeline cannot draw before touching the GPU: a
        // partial frame that looks complete is the failure mode to avoid.
        let mut ops = Vec::new();
        for item in &list.items {
            match &item.paint {
                Paint::FillRect { rect, color, border_radius, opacity }
                    if *border_radius <= 0.0 && *opacity >= 1.0 && item.clip.is_none() =>
                {
                    ops.push((item.clone(), (rect.x, rect.y, rect.width, rect.height), *color));
                }
                other => {
                    return Err(Error::Unsupported(op_name(other).to_string()));
                }
            }
        }
        unsafe {
            let descriptor = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::RGBA8Unorm,
                width as usize,
                height as usize,
                false,
            );
            descriptor.setUsage(MTLTextureUsage::RenderTarget);
            descriptor.setStorageMode(MTLStorageMode::Shared);
            let texture = self
                .device
                .newTextureWithDescriptor(&descriptor)
                .ok_or_else(|| Error::Gpu("no texture".to_string()))?;
            self.encode(&ops, &texture, width, height)?;
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            let region = objc2_metal::MTLRegion {
                origin: objc2_metal::MTLOrigin { x: 0, y: 0, z: 0 },
                size: objc2_metal::MTLSize {
                    width: width as usize,
                    height: height as usize,
                    depth: 1,
                },
            };
            let target = std::ptr::NonNull::new(pixels.as_mut_ptr() as *mut std::ffi::c_void)
                .expect("a heap buffer is never null");
            texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                target,
                (width * 4) as usize,
                region,
                0,
            );
            Ok(pixels)
        }
    }
}

unsafe fn compile(
    device: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLLibrary>>, Error> {
    let source = NSString::from_str(SHADER);
    let options = MTLCompileOptions::new();
    unsafe {
        device
            .newLibraryWithSource_options_error(&source, Some(&options))
            .map_err(|e| Error::Gpu(describe(&e)))
    }
}

/// The driver's own message, so a failure names itself.
fn describe(error: &NSError) -> String {
    error.localizedDescription().to_string()
}

fn op_name(paint: &Paint) -> &'static str {
    match paint {
        Paint::FillRect { .. } => "FillRect (rounded, translucent or clipped)",
        Paint::Gradient { .. } => "Gradient",
        Paint::BoxShadow { .. } => "BoxShadow",
        Paint::BorderRect { .. } => "BorderRect",
        Paint::Image { .. } => "Image",
        Paint::TextRun { .. } => "TextRun",
    }
}
