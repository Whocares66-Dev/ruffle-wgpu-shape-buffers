//! Minimal repro for upstream Ruffle:
//! `WgpuRenderBackend::register_shape_internal` allocates 3 separate `wgpu::Buffer`s per registered
//! shape/glyph (`vertex_buffer`, `index_buffer`, and an unconditional 0-byte `uniform_buffer` even
//! for solid-color shapes with zero gradients).

use std::time::Instant;

use ruffle_render::backend::RenderBackend;
use ruffle_render::bitmap::{BitmapHandle, BitmapSize, BitmapSource};
use ruffle_render::shape_utils::DistilledShape;
use ruffle_render_wgpu::backend::WgpuRenderBackend;
use swf::{
    Color, Compression, FillStyle, Fixed8, Header, PlaceObject, PlaceObjectAction, Point, PointDelta, Rectangle, Shape,
    ShapeFlag, ShapeRecord, ShapeStyles, StyleChangeData, Tag, Twips,
};
use wgpu::util::DeviceExt;

struct EmptyBitmapSource;
impl BitmapSource for EmptyBitmapSource {
    fn bitmap_size(&self, _id: u16) -> Option<BitmapSize> {
        None
    }
    fn bitmap_handle(&self, _id: u16, _renderer: &mut dyn RenderBackend) -> Option<BitmapHandle> {
        None
    }
}

fn solid_quad_shape(id: u16) -> Shape {
    Shape {
        version: 4,
        id,
        shape_bounds: Rectangle {
            x_min: Twips::new(0),
            x_max: Twips::new(500),
            y_min: Twips::new(-500),
            y_max: Twips::new(0),
        },
        edge_bounds: Rectangle {
            x_min: Twips::new(0),
            x_max: Twips::new(500),
            y_min: Twips::new(-500),
            y_max: Twips::new(0),
        },
        flags: ShapeFlag::empty(),
        styles: ShapeStyles {
            fill_styles: vec![FillStyle::Color(Color::WHITE)],
            line_styles: Vec::new(),
        },
        shape: vec![
            ShapeRecord::StyleChange(Box::new(StyleChangeData {
                move_to: Some(Point::new(Twips::new(0), Twips::new(0))),
                fill_style_0: Some(1),
                fill_style_1: None,
                line_style: None,
                new_styles: None,
            })),
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(500), Twips::new(0)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(0), Twips::new(-500)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(-500), Twips::new(0)),
            },
            ShapeRecord::StraightEdge {
                delta: PointDelta::new(Twips::new(0), Twips::new(500)),
            },
        ],
    }
}

#[derive(Default)]
struct MemSample {
    footprint: String,
    ioaccel_resident: String,
    ioaccel_dirty: String,
    ioaccel_regions: String,
    rss_mib: f64,
}

fn sample_mem() -> MemSample {
    let mut s = MemSample::default();
    let pid = std::process::id().to_string();
    if let Ok(out) = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        && let Ok(kb) = String::from_utf8_lossy(&out.stdout).trim().parse::<f64>()
    {
        s.rss_mib = kb / 1024.0;
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/bin/vmmap")
        .args(["--summary", &pid])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Physical footprint:") {
                s.footprint = rest.trim().to_owned();
            } else if line.starts_with("IOAccelerator ") {
                let cols: Vec<&str> = line["IOAccelerator".len()..].split_whitespace().collect();
                if cols.len() >= 5 {
                    s.ioaccel_resident = cols[1].to_owned();
                    s.ioaccel_dirty = cols[2].to_owned();
                    s.ioaccel_regions = cols[cols.len() - 1].to_owned();
                }
            }
        }
    }
    s
}

fn print_sample(label: &str, s: &MemSample) {
    if !s.footprint.is_empty() {
        println!(
            "  {label:<38} rss={:6.1} MiB  phys={:<8} IOAccelerator(res={}, dirty={}, regions={})",
            s.rss_mib, s.footprint, s.ioaccel_resident, s.ioaccel_dirty, s.ioaccel_regions
        );
    } else {
        println!("  {label:<38} rss={:6.1} MiB", s.rss_mib);
    }
}

fn write_repro_swf(path: &str, count: usize) {
    let count = count.min(u16::MAX as usize - 1) as u16;
    let mut tags = Vec::with_capacity(count as usize * 2 + 1);
    for id in 1..=count {
        tags.push(Tag::DefineShape(Box::new(solid_quad_shape(id))));
        tags.push(Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action: PlaceObjectAction::Place(id),
            depth: id,
            matrix: None,
            color_transform: None,
            ratio: None,
            name: None,
            clip_depth: None,
            class_name: None,
            filters: None,
            background_color: None,
            blend_mode: None,
            clip_actions: None,
            has_image: false,
            is_bitmap_cached: None,
            is_visible: None,
            amf_data: None,
        })));
    }
    tags.push(Tag::ShowFrame);
    let header = Header {
        compression: Compression::Zlib,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(64.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(64.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("write repro swf");
    std::fs::write(path, &out).expect("save repro swf");
    println!("Wrote {path} ({} bytes: {count} DefineShape4 solid quads placed on stage)", out.len());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut write_swf_path: Option<String> = None;
    let mut count: usize = 2000;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--write-swf" {
            if let Some(path) = args.get(i + 1) {
                write_swf_path = Some(path.clone());
                i += 2;
                continue;
            }
        } else if let Ok(n) = args[i].parse::<usize>() {
            count = n;
        }
        i += 1;
    }

    if let Some(path) = write_swf_path {
        write_repro_swf(&path, count);
        return;
    }

    let mut backend = WgpuRenderBackend::for_offscreen(
        (64, 64),
        wgpu::Backends::PRIMARY,
        wgpu::PowerPreference::HighPerformance,
    )
    .expect("create headless WgpuRenderBackend");

    let info = backend.descriptors().adapter.get_info();
    // Each tessellated solid quad is 4 PosColorVertex (4 * 24 B = 96 B) + 6 u32 indices (24 B) = 120 B.
    let raw_vertex_bytes = count * 4 * 24;
    let raw_index_bytes = count * 6 * 4;
    let raw_total_kib = (raw_vertex_bytes + raw_index_bytes) as f64 / 1024.0;

    println!("Adapter: {} ({:?})", info.name, info.backend);
    println!(
        "Payload: {count} solid-color quad shapes (0 gradients) = {raw_total_kib:.1} KiB raw geometry ({} B/shape)",
        4 * 24 + 6 * 4
    );
    println!(
        "Ruffle register_shape_internal creates: {} live wgpu::Buffers (vertex + index) + {} transient 0-byte uniform buffers\n",
        count * 2,
        count
    );

    let before = sample_mem();
    print_sample("baseline (empty WgpuRenderBackend)", &before);

    // 1. Control: pack the exact same raw geometry into 2 shared wgpu::Buffers (1 vertex + 1 index).
    let t_packed = Instant::now();
    let packed_vb = backend
        .descriptors()
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("packed_vertices"),
            contents: &vec![0u8; raw_vertex_bytes],
            usage: wgpu::BufferUsages::VERTEX,
        });
    let packed_ib = backend
        .descriptors()
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("packed_indices"),
            contents: &vec![0u8; raw_index_bytes],
            usage: wgpu::BufferUsages::INDEX,
        });
    let packed_ms = t_packed.elapsed().as_secs_f64() * 1000.0;
    let after_packed = sample_mem();
    print_sample(&format!("after 2 packed buffers ({packed_ms:.1} ms)"), &after_packed);
    drop((packed_vb, packed_ib));

    // 2. Ruffle: register `count` shapes via `WgpuRenderBackend::register_shape`.
    let shape = solid_quad_shape(1);
    let t_ruffle = Instant::now();
    let mut handles = Vec::with_capacity(count);
    for _ in 0..count {
        let distilled: DistilledShape = (&shape).into();
        handles.push(backend.register_shape(distilled, &EmptyBitmapSource));
    }
    let ruffle_ms = t_ruffle.elapsed().as_secs_f64() * 1000.0;
    let after_ruffle = sample_mem();
    print_sample(
        &format!("after {count} register_shape ({ruffle_ms:.1} ms)"),
        &after_ruffle,
    );

    let rss_delta_mib = after_ruffle.rss_mib - before.rss_mib;
    let amp = (rss_delta_mib * 1024.0) / raw_total_kib;
    println!(
        "\nDelta vs baseline: +{rss_delta_mib:.1} MiB RSS for {raw_total_kib:.1} KiB geometry (~{amp:.0}x amplification)"
    );
    drop(handles);
}
