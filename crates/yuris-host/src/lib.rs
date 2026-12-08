//! Bounded image decoding and software drawing for a YU-RIS host.

mod audio;
mod audio_limiter;
mod audio_output;
mod bitmap;
mod blur;
#[cfg(windows)]
mod calendar;
mod composite;
mod effects;
mod fixed_resize;
mod font;
mod image_export;
mod jpeg;
mod layer_key;
mod math;
#[cfg(test)]
mod matrix;
mod mixer;
pub mod movie;
mod png;
mod present;
mod resample;
mod scene;
mod texture;
mod transition;
mod ymv;

pub use audio::{
    Audio, AudioDecoder, AudioInfo, Pcm, decode_audio, probe_audio, probe_stream_audio,
};
pub use audio_limiter::Limiter;
pub use audio_output::{
    AudioDevice, AudioDeviceStatus, AudioOutput, OUTPUT_LATENCY_MS, OUTPUT_MAX_LATENCY_MS,
    OUTPUT_RATE,
};
pub use bitmap::{
    MAX_FILE_BYTES, Pixel, Pixels, crop, decode, decode_asset, dimensions, image_extension,
    image_signature, resize, save_png, surface,
};
pub use blur::Blur5;
#[cfg(windows)]
pub use calendar::WindowsCalendar;
pub use composite::{Blend, Rect, SoftwareBlend, blit, blit_native, merge_native};
pub use effects::PixelEffect;
pub use fixed_resize::{ResizeAxes, ResizePass};
pub use font::{FontCharset, FontEntry, Fonts, GlyphPaint, TextStyle, TextVersion};
pub use image_export::export_image;
pub use layer_key::{layer_key, main_layer_name};
pub use math::NativeMath;
pub use mixer::{AudioMixer, AudioSink, PcmWaveWriter};
pub use present::Presenter;
pub use resample::ResizeFilter;
pub use scene::{Bitmap, Layer, Scene, Stacking};
pub use texture::{Texture, TextureDevice, TextureDraw, TextureTransform};
pub use transition::{BitmapFade, TextureFade, Transition};
pub use ymv::{Ymv, YmvInfo};
