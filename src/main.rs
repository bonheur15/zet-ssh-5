use winit::event_loop::EventLoop;
use zet_ssh::app::App;

fn main() {
    env_logger::init();

    let cfg = zet_ssh::config::AppConfig::load();
    let event_loop = EventLoop::new().expect("failed to create event loop");
    let mut app = App::new(cfg);
    event_loop.run_app(&mut app).expect("event loop failed");
}
