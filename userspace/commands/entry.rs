// Each command is a separate ELF; the command name is never used for authority.
#[unsafe(no_mangle)]
pub extern "C" fn _start(start: &tempori::Start) -> ! {
    let mut args = [0; 256];
    let mut used = 0;
    for word in tempori::strings(&start.args).skip(1) {
        if used != 0 {
            args[used] = b' ';
            used += 1;
        }
        args[used..used + word.len()].copy_from_slice(word);
        used += word.len();
    }
    super::run(&args[..used]);
    tempori::exit(0)
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    tempori::exit(3)
}
