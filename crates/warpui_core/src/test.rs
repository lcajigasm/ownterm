use ctor::ctor;

// Keep concurrent diagnostics out of libtest's stdout results parsed by critical_tests.sh.
#[ctor]
fn init() {
    simplelog::WriteLogger::init(
        simplelog::LevelFilter::Info,
        simplelog::Config::default(),
        std::io::stderr(),
    )
    .unwrap()
}
