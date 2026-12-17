# tempori-tgz

no_std library for the TGZD 0666:0009 revision 10 bench. Based on
mc_ecat 9e0c94a (src/ethercat/tgz.rs) and the manufacturer's CoE
object library https://tgd-hw.github.io/tgmanGH/en/Manual/CZ/SW/COEFW/md/objects.html

One exclusive station. An application calls configure_pass(&mut ec,
period_us) in PRE-OP only with both axes independently inhibited. AL
status and status registers are extra checks, NOT a safety interlock.
The method is never invoked by boot, encoder or a UDP request.
It verifies identity and checks the lower three native status bits on
both axes before writes. An error may mean a partial change: stop and
inspect, no automated retry or rollback. After a successful changed
stage it requests and checks INIT; the caller must restart PRE-OP and
revalidate. Ready means the SDO checks passed, NOT permission to move.

Capture before any changes on this bench: D-mode 7; 6060/6061 1/1,
2010 500 us, 60c2 5 * 10^-4 s, assignments 1721/1b21, actual 32/32.
Do not infer a 2 ms period from the previous native exchange test.
Only axis 1 is configured for CSP; the two 20-byte feedback records
are decoded separately, with signed position and torque. Inputs require
1701/1b01 and 40/40. The existing Native OP path refuses CSP. The commissioning path does not enable the drive or save to flash.
The separate encoder app uses the decoder only. Read-only feedback was compared with SDO on the bench. No live motion qualification.

`csp_position_image` serializes the first position field for verified 40/40 CSP metadata. The other 36 bytes stay zero. It never submits a datagram.

The separate motion module generates control words and bounded position
targets. It is not automatically invoked. See docs/ethercat.md for the
strict device contract and simulation-only validation boundary.
