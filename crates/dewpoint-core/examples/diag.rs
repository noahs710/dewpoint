use dewpoint_core::ble;
use dewpoint_core::device::PuffcoDevice;
use std::time::Duration;

#[tokio::main]
async fn main() {
    let want = std::env::args().nth(1);
    let devs = ble::scan(Duration::from_secs(5)).await.expect("scan");
    for d in &devs {
        println!("found {:22} {} rssi={:?} hint={} id={}", d.name, d.address, d.rssi, d.hint, d.id);
    }
    let target = match &want {
        Some(w) => devs.iter().find(|d| d.name.eq_ignore_ascii_case(w) || d.address.eq_ignore_ascii_case(w)),
        None => devs.iter().find(|d| d.is_puffco),
    }
    .expect("no matching device");
    println!("connecting to {} {}", target.name, target.id);
    let (link, _) = ble::connect(&target.id).await.expect("connect");
    let dev = PuffcoDevice::open(link).await.expect("open");
    println!("identity: family={:?} fw_api={:#x} ({}) fw_version={:#x} serial={} mac={} hw={}", dev.family, dev.identity.fw_api, dev.identity.fw_api, dev.identity.fw_version, dev.identity.serial, dev.identity.mac, dev.identity.hardware);
    let paths = [
        "/p/bat/soc", "/p/bat/chg/stat", "/p/bat/chg/src", "/p/bat/volt", "/p/bat/curr", "/p/bat/temp", "/p/bat/cap",
        "/p/app/info/dpd", "/p/app/info/dtot", "/p/app/info/drem", "/p/app/odom/0/nc", "/p/app/odom/0/tm", "/p/app/odom/1/nc", "/p/app/odom/1/tm", "/p/app/nhc",
        "/p/sys/uptm", "/p/sys/hw/ver", "/p/sys/hw/ser", "/p/sys/bt/mac", "/p/sys/fw/ver", "/p/sys/fw/api", "/p/sys/fw/gith", "/p/sys/hw/mdcd",
        "/p/app/stat/tott", "/p/app/stat/elap", "/p/app/stat/id", "/p/app/hcs", "/p/app/rdym/hc", "/u/app/ui/lbrt", "/p/app/ltrn/colr", "/u/sys/bday", "/p/htr/chmt",
        "/p/app/thc/temp", "/p/app/htr/temp", "/p/app/htr/tcmd", "/u/bat/msoc", "/u/app/lbws", "/p/bat/chg/etf", "/p/app/odom/0/bt", "/u/app/hc/0/name", "/u/app/hc/0/temp", "/u/app/hc/0/time", "/u/app/hc/0/colr", "/u/app/hc/3/colr", "/u/app/hc/0/btmp", "/u/app/hc/0/btim", "/u/app/hc/0/intn", "/p/app/stat/tott", "/p/sys/fw/ver", "/p/app/ltrn/cmd", "/p/app/ltrn/remt",
    ];
    for p in paths {
        match dev.read_raw(p, 64).await {
            Ok(b) => println!("{p:22} len={:2} {:02x?} ascii={:?}", b.len(), b, String::from_utf8_lossy(&b)),
            Err(e) => println!("{p:22} ERR {e}"),
        }
    }
    dev.client.shutdown().await;
}
