use std::fs;
use std::path::Path;

use sh3d_video::{
    JavaJfifDensityUnit, JavaJpegMetadata, JavaJpegSubsampling, JavaJpegWriteOptions,
    JdkImageIoConfig, JdkImageIoEncoder, JdkImageIoError, MjpegFrame, QuickTimeMode,
    QuickTimeOptions, mux_mjpeg_mov,
};

fn bundled_config() -> JdkImageIoConfig {
    JdkImageIoConfig::bundled(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
}

#[test]
fn bundled_provider_matches_java_8u502_and_original_mov_frames() {
    let encoder = JdkImageIoEncoder::launch(&bundled_config()).unwrap();
    assert_eq!(encoder.provider().java_version, "1.8.0_502");
    assert_eq!(
        encoder.provider().writer_class,
        "com.sun.imageio.plugins.jpeg.JPEGImageWriter"
    );
    assert_eq!(encoder.provider().vendor, "Oracle Corporation");
    assert_eq!(encoder.provider().version, "0.5");

    let options = JavaJpegWriteOptions::default();
    let red = encoder
        .encode_rgb(2, 2, &[255, 0, 0].repeat(4), &options)
        .unwrap();
    let blue = encoder
        .encode_rgb(2, 2, &[0, 0, 255].repeat(4), &options)
        .unwrap();
    let movie = include_bytes!("fixtures/jmf-two-frame.mov");
    assert_eq!(red, movie[606..1239]);
    assert_eq!(blue, movie[1239..1872]);
    let encoded = mux_mjpeg_mov(
        2,
        2,
        25,
        &[MjpegFrame { jpeg: red }, MjpegFrame { jpeg: blue }],
        &QuickTimeOptions {
            mode: QuickTimeMode::JavaMediaFramework,
            ..QuickTimeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(encoded.bytes, movie);
}

#[test]
fn java_encoder_rejects_bad_sizes_before_ipc() {
    let mut config = bundled_config();
    config.max_width = 4;
    config.max_height = 4;
    config.max_pixels = 16;
    let encoder = JdkImageIoEncoder::launch(&config).unwrap();
    assert_eq!(
        encoder.encode_rgb(5, 1, &[0; 15], &JavaJpegWriteOptions::default()),
        Err(JdkImageIoError::Limit("dimensions"))
    );
    assert_eq!(
        encoder.encode_rgb(2, 2, &[0; 11], &JavaJpegWriteOptions::default()),
        Err(JdkImageIoError::InvalidRequest("RGB byte count"))
    );
}

#[test]
fn adversarial_frames_match_independent_java_goldens_byte_for_byte() {
    let encoder = JdkImageIoEncoder::launch(&bundled_config()).unwrap();
    let default = JavaJpegWriteOptions::default();
    assert_jpeg(
        &encoder,
        1,
        1,
        &[0, 0, 0],
        &default,
        include_bytes!("fixtures/imageio-jdk8/black-1x1-default.jpg"),
    );
    assert_jpeg(
        &encoder,
        3,
        2,
        &[
            255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 127, 129, 254,
        ],
        &default,
        include_bytes!("fixtures/imageio-jdk8/adversarial-3x2-default.jpg"),
    );

    let rgba = transparent_rgba();
    assert_eq!(
        encoder.encode_rgba(5, 3, &rgba, &default).unwrap(),
        include_bytes!("fixtures/imageio-jdk8/transparent-5x3-default.jpg")
    );

    let checker_7x5 = checker(7, 5);
    assert_jpeg(
        &encoder,
        7,
        5,
        &checker_7x5,
        &options(Some(25), None, JavaJpegSubsampling::ProviderDefault),
        include_bytes!("fixtures/imageio-jdk8/checker-7x5-quality25.jpg"),
    );
    assert_jpeg(
        &encoder,
        7,
        5,
        &checker_7x5,
        &options(Some(90), None, JavaJpegSubsampling::ProviderDefault),
        include_bytes!("fixtures/imageio-jdk8/checker-7x5-quality90.jpg"),
    );
    assert_jpeg(
        &encoder,
        16,
        8,
        &gradient(16, 8),
        &options(Some(100), None, JavaJpegSubsampling::ProviderDefault),
        include_bytes!("fixtures/imageio-jdk8/gradient-16x8-quality100.jpg"),
    );
}

#[test]
fn progressive_sampling_and_metadata_match_independent_java_goldens() {
    let encoder = JdkImageIoEncoder::launch(&bundled_config()).unwrap();
    let gradient_9x7 = gradient(9, 7);
    assert_jpeg(
        &encoder,
        9,
        7,
        &gradient_9x7,
        &JavaJpegWriteOptions {
            progressive: Some(true),
            ..JavaJpegWriteOptions::default()
        },
        include_bytes!("fixtures/imageio-jdk8/gradient-9x7-progressive.jpg"),
    );
    assert_jpeg(
        &encoder,
        9,
        7,
        &gradient_9x7,
        &JavaJpegWriteOptions {
            progressive: Some(false),
            ..JavaJpegWriteOptions::default()
        },
        include_bytes!("fixtures/imageio-jdk8/gradient-9x7-sequential.jpg"),
    );

    let checker_11x9 = checker(11, 9);
    for (subsampling, golden) in [
        (
            JavaJpegSubsampling::Yuv444,
            include_bytes!("fixtures/imageio-jdk8/checker-11x9-444.jpg").as_slice(),
        ),
        (
            JavaJpegSubsampling::Yuv422,
            include_bytes!("fixtures/imageio-jdk8/checker-11x9-422.jpg").as_slice(),
        ),
        (
            JavaJpegSubsampling::Yuv420,
            include_bytes!("fixtures/imageio-jdk8/checker-11x9-420.jpg").as_slice(),
        ),
    ] {
        assert_jpeg(
            &encoder,
            11,
            9,
            &checker_11x9,
            &JavaJpegWriteOptions {
                quality: Some(75),
                progressive: Some(false),
                subsampling,
                metadata: JavaJpegMetadata::ProviderDefault,
            },
            golden,
        );
    }

    let gradient_8x6 = gradient(8, 6);
    for (metadata, golden) in [
        (
            JavaJpegMetadata::Comment("Sweet Home 3D r9047".into()),
            include_bytes!("fixtures/imageio-jdk8/gradient-8x6-comment.jpg").as_slice(),
        ),
        (
            JavaJpegMetadata::StripJfif,
            include_bytes!("fixtures/imageio-jdk8/gradient-8x6-no-jfif.jpg").as_slice(),
        ),
        (
            JavaJpegMetadata::JfifDensity {
                unit: JavaJfifDensityUnit::DotsPerInch,
                x_density: 300,
                y_density: 300,
            },
            include_bytes!("fixtures/imageio-jdk8/gradient-8x6-density300dpi.jpg").as_slice(),
        ),
    ] {
        assert_jpeg(
            &encoder,
            8,
            6,
            &gradient_8x6,
            &JavaJpegWriteOptions {
                quality: Some(80),
                progressive: Some(false),
                subsampling: JavaJpegSubsampling::ProviderDefault,
                metadata,
            },
            golden,
        );
    }
}

#[test]
fn helper_enforces_output_and_parameter_limits() {
    let mut config = bundled_config();
    config.max_output_bytes = 1_024;
    let encoder = JdkImageIoEncoder::launch(&config).unwrap();
    let error = encoder
        .encode_rgb(
            64,
            64,
            &gradient(64, 64),
            &options(Some(100), None, JavaJpegSubsampling::Yuv444),
        )
        .unwrap_err();
    assert!(
        matches!(error, JdkImageIoError::Helper(message) if message.contains("JPEG output limit"))
    );
    assert_eq!(
        encoder.encode_rgb(
            1,
            1,
            &[0, 0, 0],
            &JavaJpegWriteOptions {
                quality: Some(0),
                ..JavaJpegWriteOptions::default()
            }
        ),
        Err(JdkImageIoError::InvalidRequest("quality"))
    );
}

#[test]
fn java_sources_and_all_binary_goldens_have_guarded_hashes() {
    assert_eq!(
        fnv64(include_bytes!("../java/sh3d/video/ExactJpegService.java")),
        0x11be_e57c_e597_06d7
    );
    assert_eq!(
        fnv64(include_bytes!("java/ImageIoJpegOracle.java")),
        0x4bce_a1b7_818e_8c02
    );
    let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/imageio-jdk8");
    for (name, size, hash) in [
        ("adversarial-3x2-default.jpg", 671, 0x98bc_c98a_3928_fe39),
        ("black-1x1-default.jpg", 631, 0x450e_329a_742c_2aa0),
        ("checker-11x9-420.jpg", 730, 0x6b32_4291_2e4d_0cdd),
        ("checker-11x9-422.jpg", 757, 0x200b_5fd8_a570_a311),
        ("checker-11x9-444.jpg", 829, 0x50e7_b00f_26ef_336d),
        ("checker-7x5-quality25.jpg", 653, 0xec32_98ef_cf0f_57a2),
        ("checker-7x5-quality90.jpg", 712, 0xafcf_3a3d_137d_3d49),
        ("gradient-16x8-quality100.jpg", 853, 0xb34b_ff6d_788a_203b),
        ("gradient-8x6-comment.jpg", 694, 0x4dd4_618a_db0b_9709),
        ("gradient-8x6-density300dpi.jpg", 671, 0x142c_0d83_5a7c_a9e8),
        ("gradient-8x6-no-jfif.jpg", 653, 0x0b05_de65_d218_81ae),
        ("gradient-9x7-progressive.jpg", 589, 0x9c5e_a87e_cf62_72ce),
        ("gradient-9x7-sequential.jpg", 679, 0x9546_7d0e_dcdb_d7eb),
        ("transparent-5x3-default.jpg", 662, 0x162e_1dea_8651_2245),
    ] {
        let bytes = fs::read(fixture_dir.join(name)).unwrap();
        assert_eq!(bytes.len(), size, "{name}");
        assert_eq!(fnv64(&bytes), hash, "{name}");
    }
}

fn assert_jpeg(
    encoder: &JdkImageIoEncoder,
    width: u32,
    height: u32,
    rgb: &[u8],
    options: &JavaJpegWriteOptions,
    golden: &[u8],
) {
    assert_eq!(
        encoder.encode_rgb(width, height, rgb, options).unwrap(),
        golden
    );
}

fn options(
    quality: Option<u8>,
    progressive: Option<bool>,
    subsampling: JavaJpegSubsampling,
) -> JavaJpegWriteOptions {
    JavaJpegWriteOptions {
        quality,
        progressive,
        subsampling,
        metadata: JavaJpegMetadata::ProviderDefault,
    }
}

fn checker(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let value = if (x + y) & 1 == 0 {
                (((x * 37) & 0xff) << 16) | 0x00ff
            } else {
                0xff0000 | (((y * 53) & 0xff) << 8)
            };
            push_rgb(&mut rgb, value);
        }
    }
    rgb
}

fn gradient(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let value = ((x * 255 / (width - 1).max(1)) << 16)
                | ((y * 255 / (height - 1).max(1)) << 8)
                | ((x * 29 + y * 47) & 0xff);
            push_rgb(&mut rgb, value);
        }
    }
    rgb
}

fn transparent_rgba() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(5 * 3 * 4);
    for index in 0_u16..15 {
        rgba.push(((index * 31) & 0xff) as u8);
        rgba.push((255_u16.wrapping_sub(index * 17) & 0xff) as u8);
        rgba.push(((index * 73) & 0xff) as u8);
        rgba.push(((index * 19) & 0xff) as u8);
    }
    rgba
}

fn push_rgb(rgb: &mut Vec<u8>, value: u32) {
    rgb.push((value >> 16) as u8);
    rgb.push((value >> 8) as u8);
    rgb.push(value as u8);
}

fn fnv64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}
