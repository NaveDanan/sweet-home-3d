//! Nonblocking owner of protocol validation, recovery snapshots, and mappings.
use sh3d_unreal::live_ipc::*;
use sh3d_unreal::{LiveArchitectureProjection, UnrealEnvironment, UnrealLight};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

type Command = Box<dyn FnOnce(&mut LiveSceneBridge) -> Result<(), LiveIpcError> + Send>;

pub(crate) struct LiveBridgeWorker {
    sender: mpsc::Sender<Command>,
    events: mpsc::Receiver<LiveSceneEvent>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl LiveBridgeWorker {
    pub fn open(config: LiveSceneConfig) -> Result<Self, String> {
        let mut bridge = LiveSceneBridge::open(config).map_err(|error| error.to_string())?;
        let (sender, commands) = mpsc::channel::<Command>();
        let (event_sender, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("sh3d-live-protocol".into())
            .spawn(move || {
                while !worker_stop.load(Ordering::Acquire) {
                    match commands.recv_timeout(Duration::from_millis(5)) {
                        Ok(command) => {
                            if let Err(error) = command(&mut bridge) {
                                eprintln!("Live scene protocol worker: {error}");
                                let _ =
                                    event_sender.send(LiveSceneEvent::Failed(error.to_string()));
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    for event in bridge.drain_events() {
                        if event_sender.send(event).is_err() {
                            return;
                        }
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            sender,
            events,
            stop,
            join: Some(join),
        })
    }

    fn submit(&self, command: Command) -> Result<(), String> {
        self.sender
            .send(command)
            .map_err(|_| "live scene worker stopped".into())
    }

    pub fn drain_events(&self) -> Vec<LiveSceneEvent> {
        self.events.try_iter().collect()
    }

    pub fn submit_complete(&self, publication: CompleteScenePublication) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge.submit_complete(publication).map(|_| ())
        }))
    }

    pub fn submit_camera(
        &self,
        generation: ModelGeneration,
        update: CameraStateUpdate,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge.submit_camera(generation, update).map(|_| ())
        }))
    }

    pub fn submit_viewport(
        &self,
        generation: ModelGeneration,
        update: ViewportStateUpdate,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge.submit_viewport(generation, update).map(|_| ())
        }))
    }

    pub fn submit_scene_object(
        &self,
        generation: ModelGeneration,
        sequence: ObjectStateSequence,
        object: SceneObject,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_scene_object(generation, sequence, object)
                .map(|_| ())
        }))
    }

    pub fn submit_scene_objects(
        &self,
        generation: ModelGeneration,
        sequence: ObjectStateSequence,
        objects: Vec<SceneObject>,
        groups: Vec<SceneObjectGroup>,
        interaction: SceneInteractionState,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_scene_objects(generation, sequence, objects, groups, interaction)
                .map(|_| ())
        }))
    }

    pub fn submit_materials(
        &self,
        generation: ModelGeneration,
        sequence: MaterialSequence,
        bindings: Vec<MaterialBinding>,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_materials(generation, sequence, bindings)
                .map(|_| ())
        }))
    }

    pub fn submit_lights(
        &self,
        generation: ModelGeneration,
        sequence: LightSequence,
        lights: Vec<UnrealLight>,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_lights(generation, sequence, lights)
                .map(|_| ())
        }))
    }

    pub fn submit_environment(
        &self,
        generation: ModelGeneration,
        sequence: EnvironmentSequence,
        environment: UnrealEnvironment,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_environment(generation, sequence, environment)
                .map(|_| ())
        }))
    }

    pub fn submit_geometry(
        &self,
        generation: ModelGeneration,
        sequence: GeometrySequence,
        projection: LiveArchitectureProjection,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_geometry(generation, sequence, projection)
                .map(|_| ())
        }))
    }

    pub fn submit_furniture_geometry(
        &self,
        generation: ModelGeneration,
        sequence: GeometrySequence,
        projection: FurnitureGeometryProjection,
    ) -> Result<(), String> {
        self.submit(Box::new(move |bridge| {
            bridge
                .submit_furniture_geometry(generation, sequence, projection)
                .map(|_| ())
        }))
    }
}

impl Drop for LiveBridgeWorker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
