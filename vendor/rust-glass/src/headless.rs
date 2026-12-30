//! Runs an app without a window: scripted input, fixed time steps, pixels
//! back. Use it for tests and to render screenshots.

use crate::app::{App, FrameInfo, FrameTimes, Peaks, run_ui};
use crate::context::Context;
use crate::geometry::vec2;
use crate::gpu::{Gpu, Renderer};
use crate::input::Event;

/// An app host without a window, for tests and screenshots.
///
/// It still needs a GPU. Time only moves when you call [`Headless::step`].
pub struct Headless {
    /// The window state, for reading what widgets did.
    pub ctx: Context,
    gpu: Gpu,
    renderer: Renderer,
    target: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    ppp: f32,
    time: f64,
    /// Timings of the last frame.
    pub info: FrameInfo,
    peaks: Peaks,
}

impl Headless {
    /// Creates a host that renders `width` by `height` pixels at
    /// `pixels_per_point`.
    ///
    /// # Errors
    ///
    /// Returns an error when no graphics adapter is available.
    pub fn new(width: u32, height: u32, pixels_per_point: f32) -> Result<Self, String> {
        let ppp = pixels_per_point;
        let gpu = Gpu::new(Gpu::instance(), None, true)?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let renderer = Renderer::new(&gpu, format);
        let mut ctx = Context::new();
        ctx.quality = crate::Quality::Full;
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("headless"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Ok(Self {
            ctx,
            gpu,
            renderer,
            view: target.create_view(&Default::default()),
            target,
            size: (width, height),
            ppp,
            time: 0.0,
            info: FrameInfo::default(),
            peaks: Peaks::default(),
        })
    }

    /// Returns the name and backend of the GPU in use.
    pub fn describe(&self) -> String {
        self.gpu.describe()
    }

    /// Advances time by `dt` seconds, runs one frame of `app` with `events` and
    /// renders it.
    pub fn step(&mut self, app: &mut dyn App, dt: f64, events: &[Event]) {
        self.time += dt;
        let ppp = self.ppp * app.zoom();
        let size = vec2(self.size.0 as f32, self.size.1 as f32) / ppp;
        let fill = crate::gpu::usable_fill(app.render_scale());
        let t0 = std::time::Instant::now();
        let runs = run_ui(&mut self.ctx, app, &self.info, size, ppp * fill, self.time, events);
        self.info.ui_ms = t0.elapsed().as_secs_f32() * 1000.0;
        for u in self.ctx.uploads.drain(..) {
            self.renderer.upload_image(u);
        }
        self.renderer.upload_atlas(&mut self.ctx.text);
        for id in self.ctx.removed_images.drain(..) {
            self.renderer.remove_image(id);
        }
        let view = &self.view;
        let t1 = std::time::Instant::now();
        self.renderer.render(&self.ctx.paint.data, view, self.size.0, self.size.1, fill);
        self.info.drawn = crate::gpu::scene_size(self.size.0, self.size.1, fill);
        self.info.encode_ms = t1.elapsed().as_secs_f32() * 1000.0;
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let stats = self.renderer.poll_stats();
        self.ctx.apply_stats(stats);
        self.info.gpu = self.renderer.frame_stats;
        let last = FrameTimes {
            ui_ms: self.info.ui_ms,
            encode_ms: self.info.encode_ms,
            gpu_ms: self.info.gpu.gpu_ms_last,
            interval_ms: (dt * 1000.0) as f32,
            runs,
        };
        self.info.last = last;
        (self.info.peak, self.info.frames) = self.peaks.add(self.time, last);
    }

    /// Runs frames of 1/60 second until nothing animates any more, for at most
    /// `max` seconds. Frames asked for later with
    /// [`Context::request_repaint_after`](crate::Context::request_repaint_after)
    /// count too, as long as they fall before the end.
    pub fn settle(&mut self, app: &mut dyn App, max: f64) {
        let end = self.time + max;
        let mut quiet = 0;
        while self.time < end && quiet < 6 {
            self.step(app, 1.0 / 60.0, &[]);
            let waiting = self.ctx.repaint_deadline().is_some_and(|at| at <= end);
            quiet = if self.ctx.wants_repaint() || waiting { 0 } else { quiet + 1 };
        }
    }

    /// Draws every frame in full when `on`, instead of only the part that
    /// changed. Use it to time how long a whole frame takes.
    pub fn set_full_redraw(&mut self, on: bool) {
        self.renderer.set_full_redraw(on);
    }

    /// Draws the inside of large blurred glass at half resolution when `on`,
    /// the default. Turn it off to compare with a frame drawn at full
    /// resolution everywhere.
    pub fn set_half_resolution(&mut self, on: bool) {
        self.renderer.set_half_resolution(on);
    }

    /// Frees the targets of the renderer, as a window that has been hidden a while does. See
    /// [`App::release_images`].
    pub fn release_targets(&mut self) {
        self.renderer.release_targets();
    }

    /// Returns `true` if the last frame was drawn only in part, because the
    /// rest did not change.
    pub fn last_frame_partial(&self) -> bool {
        let (w, h) = self.info.drawn;
        self.info.gpu.redrawn_px < w.next_multiple_of(32) as u64 * h.next_multiple_of(32) as u64
    }

    /// Returns the pixels of the last frame, row by row, in RGBA order with 8
    /// bits per channel.
    pub fn pixels(&self) -> Vec<u8> {
        let (w, h) = self.size;
        let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pixels"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.gpu.queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        if let Ok(view) = buf.slice(..).get_mapped_range() {
            for y in 0..h {
                let a = (y * row) as usize;
                out.extend_from_slice(&view[a..a + (w * 4) as usize]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn a_frame_after_the_targets_were_freed_looks_the_same() {
        struct Scene(Option<ImageId>);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let id = *self.0.get_or_insert_with(|| {
                    let pixels = (0..64 * 64u32).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 4) as u8, 128, 255]).collect();
                    ctx.add_image(64, 64, pixels)
                });
                let mut p = ctx.background();
                p.gradient(rect(0., 0., 160., 120.), 0., Color::hex(0x204080), Color::hex(0xf08020), vec2(0.3, 1.));
                p.image(rect(20., 20., 64., 64.), 8., id, rect(0., 0., 1., 1.), Color::WHITE);
                p.glass(&Glass::new(rect(50., 40., 90., 60.), 16., Material::blur(12.)));
            }
        }
        let mut host = Headless::new(160, 120, 1.).unwrap();
        let mut scene = Scene(None);
        host.step(&mut scene, 0.016, &[]);
        let before = host.pixels();
        host.release_targets();
        host.step(&mut scene, 0.016, &[]);
        assert!(!host.last_frame_partial(), "the targets came back empty, so all of it has to be drawn");
        let changed = host.pixels().iter().zip(&before).filter(|(a, b)| a != b).count();
        assert_eq!(changed, 0, "the frame drawn on new targets differs");
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn shapes_show_their_colors_inside_a_mask_and_with_a_pipeline_of_their_own() {
        struct Scene(Option<ImageId>);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let id = *self.0.get_or_insert_with(|| ctx.add_image(64, 64, [200, 100, 50, 255].repeat(64 * 64)));
                let mut p = ctx.background();
                p.fill(rect(0., 0., 160., 120.), 0., Color::hex(0x102040));
                p.fill(rect(10., 10., 40., 30.), 0., Color::WHITE);
                p.image(rect(60., 10., 32., 32.), 0., id, rect(0., 0., 1., 1.), Color::WHITE);
                // A list: a row well inside, which needs no mask, and one over its edge.
                let m = p.add_mask(rect(10., 50., 100., 60.), 12., false, crate::paint::Feather::default());
                p.with_mask(m, |p| {
                    p.fill(rect(30., 60., 40., 20.), 0., Color::hex(0xe0c020));
                    p.fill(rect(0., 90., 40., 30.), 0., Color::hex(0xe0c020));
                });
                p.waves(rect(120., 60., 40., 60.), 1., [0.; 4]);
            }
        }
        let mut host = Headless::new(160, 120, 1.).unwrap();
        host.step(&mut Scene(None), 0.016, &[]);
        let px = host.pixels();
        let at = |x: usize, y: usize| [px[(y * 160 + x) * 4], px[(y * 160 + x) * 4 + 1], px[(y * 160 + x) * 4 + 2]];
        let near = |got: [u8; 3], want: u32, what: &str| {
            let want = [(want >> 16) as u8, (want >> 8) as u8, want as u8];
            assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2), "{what}: {got:?}, not {want:?}");
        };
        near(at(5, 5), 0x102040, "background");
        near(at(30, 25), 0xffffff, "fill");
        near(at(76, 26), 0xc86432, "image");
        near(at(50, 70), 0xe0c020, "row inside the list");
        near(at(30, 100), 0xe0c020, "row over the edge, inside");
        near(at(5, 100), 0x102040, "row over the edge, outside");
        let waves = at(140, 90);
        assert!(waves.iter().zip(at(5, 5)).any(|(a, b)| a.abs_diff(b) > 10), "waves: {waves:?}");
        let g = host.info.gpu;
        // Only the row over the edge works its mask out, 41 by 32 pixels with its edge. The row
        // inside would add 42 by 22.
        assert!(g.masked_px > 0 && g.masked_px <= 42 * 33, "{g:?}");
        assert!(g.shaded_px >= 160 * 120, "{g:?}");
    }

    /// Pixels in which two renders differ by more than one step.
    fn differ(a: &[u8], b: &[u8]) -> usize {
        a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 1).count()
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn the_lean_pipeline_draws_what_the_full_one_does() {
        struct Scene;
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let big = ctx.text.layout("Lean glyphs", &TextStyle::new(22.0));
                let small = ctx.text.layout("and small ones", &TextStyle::new(11.0));
                let mut p = ctx.background();
                p.gradient(rect(0., 0., 200., 140.), 0., Color::hex(0x204080), Color::hex(0xf08020), vec2(0.3, 1.));
                p.shadow(rect(20., 20., 120., 70.), 18., 10., Color::BLACK.fade(0.5));
                p.fill(rect(20., 20., 120., 70.), 18., Color::hex(0xf0e8d0).fade(0.9));
                p.stroke(rect(26., 26., 108., 58.), 12., 1.5, Color::hex(0x305070));
                p.text(vec2(32., 34.), &big, Color::hex(0x101820));
                p.text(vec2(32., 66.), &small, Color::hex(0x903010).fade(0.8));
                p.fill(rect(150., 100., 40., 30.), 0., Color::hex(0x20c060));
                p.line(vec2(150., 20.), vec2(190., 80.), 2., Color::WHITE);
            }
        }
        let draw = |lean: bool| {
            crate::gpu::NO_LEAN.with(|c| c.set(!lean));
            let mut host = Headless::new(200, 140, 1.).unwrap();
            host.step(&mut Scene, 0.016, &[]);
            host.pixels()
        };
        let (lean, full) = (draw(true), draw(false));
        crate::gpu::NO_LEAN.with(|c| c.set(false));
        assert_eq!(differ(&lean, &full), 0);
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn a_kept_background_shows_what_drawing_it_would() {
        /// A background of two layers over all of the scene; widgets that move over it each
        /// frame, and from the fourth on a background of another color.
        struct Scene(Option<ImageId>, u32);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let glow = *self.0.get_or_insert_with(|| {
                    let pixels = (0..32 * 32u32).flat_map(|i| [255, 200, (i % 32 * 8) as u8, (i / 32 * 8) as u8]).collect();
                    ctx.add_image(32, 32, pixels)
                });
                let n = self.1;
                let all = rect(-20., -20., 260., 200.);
                let mut p = ctx.background();
                let top = if n < 3 { 0x204080 } else { 0x802040 };
                p.gradient(all, 0., Color::hex(top), Color::hex(0xf08020), vec2(0.3, 1.));
                p.image(all, 0., glow, rect(0., 0., 1., 1.), Color::WHITE.fade(0.6));
                let l = ctx.layer(Id::new("widgets"), Order::Content);
                let screen = ctx.screen;
                let mut p = ctx.painter(l, screen);
                // From the sixth frame on only the small fill moves, so only a part is drawn.
                let x = 10. + n.min(4) as f32 * 9.;
                p.fill(rect(x, 30., 80., 40.), 12., Color::hex(0xf0e8d0));
                p.fill(rect(20. + n as f32 * 3., 100., 12., 12.), 3., Color::hex(0x20c060));
            }
        }
        let mut host = Headless::new(200, 140, 1.).unwrap();
        let mut scene = Scene(None, 0);
        let mut kept = Vec::new();
        for n in 0..7 {
            scene.1 = n;
            host.step(&mut scene, 0.016, &[]);
            kept.push(host.info.gpu.kept_px > 0);
            let mut fresh = Headless::new(200, 140, 1.).unwrap();
            fresh.step(&mut Scene(None, n), 0.016, &[]);
            assert_eq!(differ(&host.pixels(), &fresh.pixels()), 0, "frame {n}");
            if n == 6 {
                assert!(host.last_frame_partial(), "only the small fill moved");
            }
        }
        // Kept from the second frame alike, copied from the third; again after the change.
        assert_eq!(kept, [false, false, true, false, false, true, true]);
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn what_an_opaque_panel_hides_is_left_out_without_a_trace() {
        // `alpha` just under 1 makes the panel see-through, so nothing under it is left out.
        struct Scene(f32);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let mut p = ctx.background();
                p.fill(rect(0., 0., 160., 120.), 0., Color::hex(0x102040));
                for i in 0..12 {
                    let x = (i % 4) as f32 * 40.;
                    let y = (i / 4) as f32 * 40.;
                    p.fill(rect(x + 2., y + 2., 36., 36.), 6., Color::hex(0x30a0e0 + i * 0x0a0400));
                }
                p.fill(rect(4., 4., 152., 112.), 24., Color::hex(0xf0e8d0).fade(self.0));
                p.fill(rect(60., 50., 40., 20.), 4., Color::hex(0xc02040));
            }
        }
        let draw = |alpha| {
            let mut host = Headless::new(160, 120, 1.).unwrap();
            host.step(&mut Scene(alpha), 0.016, &[]);
            host.pixels()
        };
        assert_eq!(differ(&draw(1.), &draw(0.999)), 0, "a shape left out showed, in a round corner say");
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn an_image_cut_by_its_clip_shows_the_same_pixels() {
        /// 0 draws the image whole, 1 under a clip, 2 not at all.
        struct Scene(Option<ImageId>, u8);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let id = *self.0.get_or_insert_with(|| {
                    let pixels = (0..64 * 64u32).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 4) as u8, 128, 255]).collect();
                    ctx.add_image(64, 64, pixels)
                });
                let mut p = ctx.background();
                p.fill(rect(0., 0., 160., 120.), 0., Color::hex(0x102040));
                if self.1 == 1 {
                    p.clip = rect(50., 30., 40., 30.);
                }
                if self.1 < 2 {
                    p.image(rect(20., 20., 100., 60.), 8., id, rect(0., 0., 1., 1.), Color::WHITE);
                }
            }
        }
        let draw = |mode| {
            let mut host = Headless::new(160, 120, 1.).unwrap();
            host.step(&mut Scene(None, mode), 0.016, &[]);
            host.pixels()
        };
        let (whole, cut, none) = (draw(0), draw(1), draw(2));
        let inside = |i: usize| (50..90).contains(&(i / 4 % 160)) && (30..60).contains(&(i / 4 / 160));
        let pick = |px: &[u8], keep: bool| px.iter().enumerate().filter(|(i, _)| inside(*i) == keep).map(|(_, v)| *v).collect::<Vec<u8>>();
        assert_eq!(differ(&pick(&whole, true), &pick(&cut, true)), 0, "the image moved or stretched under its clip");
        assert_ne!(differ(&pick(&whole, true), &pick(&none, true)), 0, "the image showed in the clip at all");
        assert_eq!(differ(&pick(&cut, false), &pick(&none, false)), 0, "something showed outside the clip");
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn a_frame_that_changed_nothing_need_not_be_sent() {
        struct Scene(f32);
        impl App for Scene {
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let mut p = ctx.background();
                p.gradient(rect(0., 0., 160., 120.), 0., Color::hex(0x204080), Color::hex(0xf08020), vec2(0.3, 1.));
                p.fill(rect(self.0, 20., 40., 30.), 8., Color::WHITE);
                p.glass(&Glass::new(rect(70., 50., 80., 60.), 16., Material::blur(12.)));
            }
        }
        let mut host = Headless::new(160, 120, 1.).unwrap();
        let mut scene = Scene(10.);
        host.step(&mut scene, 0.016, &[]);
        host.step(&mut scene, 0.016, &[]);
        let shown = host.pixels();
        let ui = |host: &mut Headless, scene: &mut Scene| {
            run_ui(&mut host.ctx, scene, &host.info, vec2(160., 120.), 1., host.time, &[]);
        };
        // The same frame again: nothing to send, and the target keeps what it shows.
        ui(&mut host, &mut scene);
        assert!(!host.renderer.prepare(&host.ctx.paint.data, 160, 120, 1.));
        host.renderer.skip();
        assert_eq!(host.renderer.frame_stats.redrawn_px, 0);
        assert!(host.pixels() == shown);
        // A frame that changed is sent. One planned for a window that was not there is drawn in
        // full with the next.
        scene.0 = 30.;
        ui(&mut host, &mut scene);
        assert!(host.renderer.prepare(&host.ctx.paint.data, 160, 120, 1.));
        host.renderer.abandon();
        host.step(&mut scene, 0.016, &[]);
        assert!(!host.last_frame_partial(), "what changed in the frame that was given up is drawn");
        let mut fresh = Headless::new(160, 120, 1.).unwrap();
        fresh.step(&mut Scene(30.), 0.016, &[]);
        fresh.step(&mut Scene(30.), 0.016, &[]);
        let differ = host.pixels().iter().zip(fresh.pixels()).filter(|(a, b)| a.abs_diff(*b) > 1).count();
        assert_eq!(differ, 0, "the frame after the one given up differs from one drawn anew");
    }

    #[test]
    #[ignore = "requires a graphics adapter"]
    fn a_frame_drawn_with_fewer_pixels_fills_the_window_the_same() {
        struct Scene(f32);
        impl App for Scene {
            fn render_scale(&self) -> f32 {
                self.0
            }
            fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
                let mut p = ctx.background();
                p.fill(rect(0., 0., 200., 150.), 0., Color::hex(0x102040));
                p.fill(rect(50., 25., 100., 75.), 12., Color::WHITE);
                p.glass(&Glass::new(rect(110., 80., 80., 60.), 16., Material::blur(12.)));
            }
        }
        // 200 by 150 points.
        let draw = |fill| {
            let mut host = Headless::new(400, 300, 2.).unwrap();
            host.step(&mut Scene(fill), 0.016, &[]);
            assert!(!host.last_frame_partial(), "a first frame is drawn in full");
            (host.info.drawn, host.ctx.pixels_per_point, host.ctx.screen.size(), host.pixels())
        };
        let (drawn, ppp, points, full) = draw(1.);
        assert_eq!((drawn, ppp, points), ((400, 300), 2., vec2(200., 150.)));
        let (drawn, ppp, points, small) = draw(0.5);
        assert_eq!((drawn, ppp, points), ((200, 150), 1., vec2(200., 150.)), "the points stay");
        // Corner to corner the same picture, softer at the edges only.
        let block = |px: &[u8], bx: usize, by: usize| {
            let mut sum = [0u32; 3];
            for y in by * 20..by * 20 + 20 {
                for x in bx * 20..bx * 20 + 20 {
                    let i = (y * 400 + x) * 4;
                    (0..3).for_each(|c| sum[c] += px[i + c] as u32);
                }
            }
            sum.map(|s| s / 400)
        };
        let mut worst = 0;
        for by in 0..15 {
            for bx in 0..20 {
                let (a, b) = (block(&full, bx, by), block(&small, bx, by));
                worst = worst.max((0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap());
            }
        }
        assert!(worst <= 24, "a block differs by {worst} of 255");
        // The middle of the white card is white, and the corner of the window is not.
        let at = |px: &[u8], x: usize, y: usize| px[(y * 400 + x) * 4];
        assert!(at(&small, 150, 120) > 240 && at(&small, 4, 4) < 40);
    }
}
