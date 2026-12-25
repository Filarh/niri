//! Raw GL shared by the effects that paint into textures of their own.

use smithay::backend::renderer::gles::{ffi, GlesTexture};
use smithay::utils::{Buffer, Size};

pub unsafe fn bind_texture(gl: &ffi::Gles2, unit: u32, texture: &GlesTexture) {
    gl.ActiveTexture(ffi::TEXTURE0 + unit);
    gl.BindTexture(ffi::TEXTURE_2D, texture.tex_id());
    for (name, value) in [
        (ffi::TEXTURE_MIN_FILTER, ffi::LINEAR),
        (ffi::TEXTURE_MAG_FILTER, ffi::LINEAR),
        (ffi::TEXTURE_WRAP_S, ffi::CLAMP_TO_EDGE),
        (ffi::TEXTURE_WRAP_T, ffi::CLAMP_TO_EDGE),
    ] {
        gl.TexParameteri(ffi::TEXTURE_2D, name, value as i32);
    }
}

/// Paints into textures, see [`set_target()`]: every pixel as is.
pub unsafe fn with_framebuffer<T>(gl: &ffi::Gles2, paint: impl FnOnce() -> T) -> T {
    let mut fbo = 0;
    gl.GenFramebuffers(1, &mut fbo);
    gl.BindFramebuffer(ffi::FRAMEBUFFER, fbo);
    gl.Disable(ffi::SCISSOR_TEST);
    gl.Disable(ffi::BLEND);
    let res = paint();
    gl.BindFramebuffer(ffi::FRAMEBUFFER, 0);
    gl.DeleteFramebuffers(1, &fbo);
    res
}

/// Attaches a texture to the bound framebuffer.
pub unsafe fn set_target(gl: &ffi::Gles2, tex: ffi::types::GLuint, size: Size<i32, Buffer>) {
    gl.Viewport(0, 0, size.w, size.h);
    gl.FramebufferTexture2D(
        ffi::DRAW_FRAMEBUFFER,
        ffi::COLOR_ATTACHMENT0,
        ffi::TEXTURE_2D,
        tex,
        0,
    );
}

/// Draws triangles whose vertices are made of the given attributes, as (location, number of floats)
/// in order. The program must already be in use.
pub unsafe fn draw_triangles<const N: usize>(
    gl: &ffi::Gles2,
    attributes: &[(ffi::types::GLint, i32)],
    vertices: &[[f32; N]],
) {
    debug_assert_eq!(
        attributes.iter().map(|(_, len)| *len).sum::<i32>(),
        N as i32
    );

    gl.BindBuffer(ffi::ARRAY_BUFFER, 0);
    let mut start = vertices.as_ptr().cast::<f32>();
    for (location, len) in attributes {
        let location = *location as u32;
        gl.EnableVertexAttribArray(location);
        // Other programs leave their attributes advancing per instance rather than per vertex.
        if gl.VertexAttribDivisor.is_loaded() {
            gl.VertexAttribDivisor(location, 0);
        }
        let stride = std::mem::size_of::<[f32; N]>() as i32;
        gl.VertexAttribPointer(location, *len, ffi::FLOAT, ffi::FALSE, stride, start.cast());
        start = start.add(*len as usize);
    }
    gl.DrawArrays(ffi::TRIANGLES, 0, vertices.len() as i32);
    for (location, _) in attributes {
        gl.DisableVertexAttribArray(*location as u32);
    }
}

/// Draws a full-size quad. The program must already be in use.
pub unsafe fn draw_quad(gl: &ffi::Gles2, attrib_vert: ffi::types::GLint) {
    let vertices = [[0., 0.], [0., 1.], [1., 1.], [0., 0.], [1., 1.], [1., 0.]];
    draw_triangles(gl, &[(attrib_vert, 2)], &vertices);
}
