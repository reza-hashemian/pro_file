//! Prints what is known about the disks of this computer. Only reads.

use pro_file_disk::{History, drives, judge, log_errors};

fn main() {
    for drive in drives().unwrap() {
        println!("{}", serde_json::to_string_pretty(&drive).unwrap());
        println!("log: {:?}", log_errors(&drive));
        for finding in judge(&drive, &History::default()) {
            println!("  {finding:?}");
        }
    }
}
