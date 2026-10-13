use eframe::egui;
#[cfg(test)]
use sh3d_render::rasterize;
use sh3d_render::{RasterCamera, RasterImage, RasterOptions, RasterScene};
use sh3d_scene::SceneGraph;
use std::{
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

type RasterRenderer = dyn Fn(&RasterScene, &RasterScene, &RasterCamera, &RasterOptions) -> Result<RasterImage, String>
    + Send
    + Sync;

pub(crate) struct RasterWorkerScene {
    pub scene: Arc<SceneGraph>,
    pub raster_scene: Arc<RasterScene>,
    pub semantic_hash: u64,
    #[cfg(test)]
    pub scene_rebuilt: bool,
    #[cfg(test)]
    pub raster_scene_rebuilt: bool,
}

type RasterSceneBuilder = Box<dyn FnOnce() -> Result<RasterWorkerScene, String> + Send>;

struct RasterJob {
    wall_view: (
        sh3d_render::wall_view::WallViewMode,
        Option<sh3d_core::ObjectId>,
        sh3d_render::wall_view::WallViewState,
    ),
    request_id: u64,
    build_scene: RasterSceneBuilder,
    camera: RasterCamera,
    options: RasterOptions,
    repaint: egui::Context,
    not_before: Instant,
}

#[derive(Default)]
struct RasterWorkerState {
    latest_request_id: u64,
    pending: Option<RasterJob>,
    shutdown: bool,
}

pub(crate) struct RasterWorkerResult {
    pub request_id: u64,
    pub output: Result<(RasterWorkerScene, RasterImage), String>,
}

pub(crate) struct RasterWorker {
    shared: Arc<(Mutex<RasterWorkerState>, Condvar)>,
    receiver: Receiver<RasterWorkerResult>,
    thread: Option<JoinHandle<()>>,
}

impl RasterWorker {
    pub fn new() -> std::io::Result<Self> {
        Self::spawn(Arc::new(|scene, shadows, camera, options| {
            sh3d_render::rasterize_with_shadow_scene(scene, shadows, camera, options)
                .map_err(|error| error.to_string())
        }))
    }

    fn spawn(renderer: Arc<RasterRenderer>) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(RasterWorkerState::default()), Condvar::new()));
        let worker_shared = Arc::clone(&shared);
        let (sender, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("sh3d-raster-preview".to_owned())
            .spawn(move || {
                loop {
                    let job = {
                        let (state, ready) = &*worker_shared;
                        let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
                        while state.pending.is_none() && !state.shutdown {
                            state = ready.wait(state).unwrap_or_else(|error| error.into_inner());
                        }
                        if state.shutdown {
                            break;
                        }
                        state
                            .pending
                            .take()
                            .expect("a signaled raster worker must have a pending job")
                    };
                    let delay = job.not_before.saturating_duration_since(Instant::now());
                    if !delay.is_zero() {
                        thread::sleep(delay);
                    }
                    {
                        let (state, _) = &*worker_shared;
                        let state = state.lock().unwrap_or_else(|error| error.into_inner());
                        if state.shutdown {
                            break;
                        }
                        if state.latest_request_id != job.request_id {
                            continue;
                        }
                    }
                    let output = (job.build_scene)().and_then(|scene| {
                        let options = job.options.with_java_scene_lighting(&scene.scene);
                        let display;
                        let visible_scene =
                            if job.wall_view.0 == sh3d_render::wall_view::WallViewMode::Full {
                                &*scene.raster_scene
                            } else {
                                let topology =
                                    sh3d_render::wall_view::WallViewTopology::new(&scene.scene);
                                let state = topology.state(
                                    job.wall_view.0,
                                    job.wall_view.1.as_ref(),
                                    job.camera
                                        .world_to_view
                                        .inverse()
                                        .transform_point3(glam::Vec3::ZERO),
                                    &job.wall_view.2,
                                );
                                display = sh3d_render::wall_view::wall_view_scene(
                                    &scene.scene,
                                    &scene.raster_scene,
                                    &state,
                                );
                                &display
                            };
                        renderer(visible_scene, &scene.raster_scene, &job.camera, &options)
                            .map(|image| (scene, image))
                    });
                    let (state, _) = &*worker_shared;
                    let state = state.lock().unwrap_or_else(|error| error.into_inner());
                    if state.shutdown {
                        break;
                    }
                    if state.latest_request_id == job.request_id {
                        let sent = sender
                            .send(RasterWorkerResult {
                                request_id: job.request_id,
                                output,
                            })
                            .is_ok();
                        if sent {
                            job.repaint.request_repaint();
                        } else {
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            shared,
            receiver,
            thread: Some(thread),
        })
    }

    #[cfg(test)]
    pub fn submit(
        &self,
        build_scene: RasterSceneBuilder,
        camera: RasterCamera,
        options: RasterOptions,
        repaint: egui::Context,
        defer: Duration,
    ) -> u64 {
        self.submit_with_wall_view(
            build_scene,
            camera,
            options,
            repaint,
            defer,
            Default::default(),
        )
    }

    pub fn submit_with_wall_view(
        &self,
        build_scene: RasterSceneBuilder,
        camera: RasterCamera,
        options: RasterOptions,
        repaint: egui::Context,
        defer: Duration,
        wall_view: (
            sh3d_render::wall_view::WallViewMode,
            Option<sh3d_core::ObjectId>,
            sh3d_render::wall_view::WallViewState,
        ),
    ) -> u64 {
        let (state, ready) = &*self.shared;
        let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
        state.latest_request_id = state.latest_request_id.wrapping_add(1);
        let request_id = state.latest_request_id;
        state.pending = Some(RasterJob {
            wall_view,
            request_id,
            build_scene,
            camera,
            options,
            repaint,
            not_before: Instant::now() + defer,
        });
        ready.notify_one();
        request_id
    }

    pub fn cancel(&self) {
        let (state, ready) = &*self.shared;
        let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
        state.latest_request_id = state.latest_request_id.wrapping_add(1);
        state.pending = None;
        ready.notify_one();
    }

    pub fn try_recv(&self) -> Result<RasterWorkerResult, TryRecvError> {
        self.receiver.try_recv()
    }
}

impl Drop for RasterWorker {
    fn drop(&mut self) {
        let (state, ready) = &*self.shared;
        let mut state = state.lock().unwrap_or_else(|error| error.into_inner());
        state.shutdown = true;
        state.latest_request_id = state.latest_request_id.wrapping_add(1);
        state.pending = None;
        ready.notify_one();
        drop(state);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sh3d_core::Home;
    use std::{
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        time::Duration,
    };

    fn worker_scene() -> RasterWorkerScene {
        RasterWorkerScene {
            scene: Arc::new(SceneGraph::from_home(&Home::default())),
            raster_scene: Arc::new(RasterScene::default()),
            semantic_hash: 0,
            #[cfg(test)]
            scene_rebuilt: true,
            #[cfg(test)]
            raster_scene_rebuilt: true,
        }
    }

    #[test]
    fn worker_matches_synchronous_rasterization() {
        let camera = RasterCamera::new(glam::Mat4::IDENTITY, 1.0);
        let options = RasterOptions {
            width: 12,
            height: 8,
            ..RasterOptions::default()
        };
        let expected = rasterize(&RasterScene::default(), &camera, &options).unwrap();
        let worker = RasterWorker::new().unwrap();
        let request_id = worker.submit(
            Box::new(|| Ok(worker_scene())),
            camera,
            options,
            egui::Context::default(),
            Duration::ZERO,
        );
        let result = worker
            .receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap();

        assert_eq!(result.request_id, request_id);
        assert_eq!(result.output.unwrap().1, expected);
    }

    #[test]
    fn superseded_geometry_job_is_discarded_and_only_completion_repaints() {
        let (started_sender, started_receiver) = mpsc::sync_channel(0);
        let (release_sender, release_receiver) = mpsc::sync_channel(0);
        let release_receiver = Arc::new(Mutex::new(release_receiver));
        let renderer = Arc::new(
            move |_: &RasterScene, _: &RasterScene, _: &RasterCamera, options: &RasterOptions| {
                Ok(RasterImage {
                    width: options.width,
                    height: options.height,
                    rgba: vec![0; options.width as usize * options.height as usize * 4],
                    diagnostics: Default::default(),
                })
            },
        ) as Arc<RasterRenderer>;
        let worker = RasterWorker::spawn(renderer).unwrap();
        let context = egui::Context::default();
        let repaint_count = Arc::new(AtomicUsize::new(0));
        let recorded_repaints = Arc::clone(&repaint_count);
        context.set_request_repaint_callback(move |_| {
            recorded_repaints.fetch_add(1, Ordering::Relaxed);
        });
        let camera = RasterCamera::new(glam::Mat4::IDENTITY, 1.0);
        let first_builder = {
            let release_receiver = Arc::clone(&release_receiver);
            Box::new(move || {
                started_sender.send(()).unwrap();
                release_receiver.lock().unwrap().recv().unwrap();
                Ok(worker_scene())
            })
        };
        let first = worker.submit(
            first_builder,
            camera,
            RasterOptions {
                width: 1,
                height: 1,
                ..RasterOptions::default()
            },
            context.clone(),
            Duration::ZERO,
        );
        started_receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let second = worker.submit(
            Box::new(|| Ok(worker_scene())),
            camera,
            RasterOptions {
                width: 2,
                height: 1,
                ..RasterOptions::default()
            },
            context,
            Duration::ZERO,
        );
        release_sender.send(()).unwrap();
        let result = worker
            .receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap();

        assert_ne!(first, second);
        assert_eq!(result.request_id, second);
        assert_eq!(result.output.unwrap().1.width, 2);
        assert!(worker.receiver.try_recv().is_err());
        let repaint_deadline = std::time::Instant::now() + Duration::from_secs(1);
        while repaint_count.load(Ordering::Relaxed) == 0
            && std::time::Instant::now() < repaint_deadline
        {
            std::thread::yield_now();
        }
        assert_eq!(repaint_count.load(Ordering::Relaxed), 1);
    }
}
