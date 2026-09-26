use std::{env, fs::File, process::ExitCode};

use sh3d_export::{CsvLengthFormat, CsvOptions, export_furniture_csv};
use sh3d_io::read_home;

fn main() -> ExitCode {
    let args = env::args_os().collect::<Vec<_>>();
    if args.len() != 3 {
        eprintln!("usage: export_csv <home.sh3d> <output.csv>");
        return ExitCode::from(2);
    }
    let document = match File::open(&args[1])
        .map_err(|error| error.to_string())
        .and_then(|file| read_home(file).map_err(|error| error.to_string()))
    {
        Ok(document) => document,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut options = CsvOptions::from_home(&document.home);
    options.length_format = CsvLengthFormat::DecimalInches;
    let report = export_furniture_csv(&document.home, &options);
    if let Err(error) = std::fs::write(&args[2], report.bytes) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    println!("{}", report.row_count);
    ExitCode::SUCCESS
}
