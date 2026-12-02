// Numeric constants from Microsoft Windows SDK mfapi.h, mfidl.h and mfreadwrite.h.
// https://learn.microsoft.com/windows/win32/medfound/media-foundation-attributes
use windows_sys::core::GUID;

pub(super) const fn guid(value: u128) -> GUID {
    GUID {
        data1: (value >> 96) as u32,
        data2: (value >> 80) as u16,
        data3: (value >> 64) as u16,
        data4: (value as u64).to_be_bytes(),
    }
}

pub(super) const MF_MT_MAJOR_TYPE: GUID = guid(0x48eba18ef8c94687bf110a74c9f96a8f);
pub(super) const MF_MT_SUBTYPE: GUID = guid(0xf7e34c9a42e84714b74bcb29d72c35e5);
pub(super) const MF_MT_FRAME_SIZE: GUID = guid(0x1652c33dd6b24012b83472030849a37d);
pub(super) const MF_MT_FRAME_RATE: GUID = guid(0xc459a2e83d2c4e44b132fee5156c7bb0);
pub(super) const MF_MT_PIXEL_ASPECT_RATIO: GUID = guid(0xc6376a1e8d0a4027be456d9a0ad39bb6);
pub(super) const MF_MT_DEFAULT_STRIDE: GUID = guid(0x644b4e481e024516b0ebc01ca9d49ac6);
pub(super) const MF_MT_GEOMETRIC_APERTURE: GUID = guid(0x667587437e5f400d980aaa8596c85696);
pub(super) const MF_MT_MINIMUM_DISPLAY_APERTURE: GUID = guid(0xd738876618fe48c6a177ee894867c8c4);
pub(super) const MF_MT_PAN_SCAN_APERTURE: GUID = guid(0x79614dde918748fbb8c74d52689de649);
pub(super) const MF_MT_PAN_SCAN_ENABLED: GUID = guid(0x4b7f6bc38b1340b2a993abf630b8204e);
pub(super) const MF_MT_YUV_MATRIX: GUID = guid(0x3e23d4502c754d25a00eb91670d12327);
pub(super) const MF_MT_VIDEO_NOMINAL_RANGE: GUID = guid(0xc21b8ee5b95640718daf325edf5cab11);
pub(super) const MF_MT_AUDIO_NUM_CHANNELS: GUID = guid(0x37e48bf5645e4c5b89deada9e29b696a);
pub(super) const MF_MT_AUDIO_SAMPLES_PER_SECOND: GUID = guid(0x5faeeae702904c319e8ac534f68d9dba);
pub(super) const MF_MT_AUDIO_BITS_PER_SAMPLE: GUID = guid(0xf2deb57f40fa4764aa33ed4f2d1ff669);
pub(super) const IID_PROPERTY_STORE: GUID = guid(0x886d8eeb8cf244468d02cdba1dbdcf99);

/// PROPERTYKEY of propsys.h.
#[repr(C)]
pub(super) struct PropertyKey {
    pub format: GUID,
    pub id: u32,
}
/// wmcodecdsp.h: the number of threads that the Windows Media Video decoder uses.
pub(super) const MFPKEY_NUMTHREADSDEC: PropertyKey = PropertyKey {
    format: guid(0x00c6281f4be64e449ed89ec5422316e4),
    id: 6,
};
pub(super) const MF_PD_DURATION: GUID = guid(0x6c990d33bb8e477a85980d5d96fcd88a);
pub(super) const MF_SOURCE_READER_DISABLE_DXVA: GUID = guid(0xaa456cfd39434a1ea77d1838c0ea2e35);
pub(super) const MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN: GUID =
    guid(0x56b67165219e456da22e2d3004c7fe56);
