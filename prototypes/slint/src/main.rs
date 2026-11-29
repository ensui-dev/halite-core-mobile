//! Desktop runner, for quick iteration and screenshots on Linux.

fn main() -> Result<(), slint::PlatformError> {
    halite_proto_slint::run()
}
