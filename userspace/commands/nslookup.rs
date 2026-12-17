#![no_std]
#![no_main]
mod entry;
mod query;
fn run(args: &[u8]) {
    query::run("nslookup", args);
}
