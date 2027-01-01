pub const VERSION: &str = match option_env!("ACCESS_VERSION") {
    Some(version) => version,
    None => "dev",
};
