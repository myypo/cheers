macro_rules! theme {
    ($name:literal) => {
        cheers::include_css!(concat!("fixtures/", $name, ".css"))
    };
}

macro_rules! theme_file {
    ($file:literal) => {
        cheers::include_css!($file)
    };
}
