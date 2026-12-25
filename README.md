# ruffle-wgpu-shape-buffers

Minimal repro showing that `ruffle_render_wgpu`'s `WgpuRenderBackend::register_shape_internal` allocates 3 separate `wgpu::Buffer`s per registered shape/glyph (`vertex_buffer`, `index_buffer`, and an unconditional 0-byte `uniform_buffer` even for solid-color shapes with zero gradients).

Pinned to upstream `ruffle-rs/ruffle` `master` at `8ac301c9348f11229d988b301eec4727d758e2fe`.

## Usage

```sh
cargo run --release
# Optional: pass shape count (default 2000)
cargo run --release -- 4000
# Regenerate standalone repro.swf (2000 DefineShape4 solid quads placed on stage)
cargo run --release -- --write-swf repro.swf
```

A pre-generated standalone `repro.swf` is included in the repository root and can be loaded directly in `ruffle_desktop` or `ruffle_web`.

## Results

Measured on Apple M4 Max (Metal):

```text
Adapter: Apple M4 Max (Metal)
Payload: 2000 solid-color quad shapes (0 gradients) = 234.4 KiB raw geometry (120 B/shape)
Ruffle register_shape_internal creates: 4000 live wgpu::Buffers (vertex + index) + 2000 transient 0-byte uniform buffers

  baseline (empty WgpuRenderBackend)     rss=  18.8 MiB  phys=10.0M    IOAccelerator(res=1056K, dirty=224K, regions=22)
  after 2 packed buffers (0.2 ms)        rss=  19.1 MiB  phys=10.3M    IOAccelerator(res=1296K, dirty=464K, regions=24)
  after 2000 register_shape (31.0 ms)    rss=  34.6 MiB  phys=27.0M    IOAccelerator(res=6208K, dirty=4688K, regions=130)

Delta vs baseline: +15.8 MiB RSS for 234.4 KiB geometry (~69x amplification)
```
