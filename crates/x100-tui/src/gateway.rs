use std::io::IsTerminal;

use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;
use x100_client::{Client, words};
use x100_core::id::DeviceId;
use x100_core::time::Timestamp;
use x100_proto::{
    GatewayState, GetDaemon, GetGateway, ListDevices, PairGateway, RevokeDevice, SetGateway,
};

use crate::args::GatewayCmd;
use crate::cli::{Stop, field, out};

pub(crate) async fn gateway(client: &Client, what: GatewayCmd) -> Result<(), Stop> {
    let state = match what {
        GatewayCmd::Status => client.request(GetGateway {}).await?,
        GatewayCmd::On {
            address,
            port,
            advertise,
        } => {
            let set = SetGateway {
                enabled: true,
                address: Some(address),
                port: port.map(Into::into),
                advertise,
            };
            let state = client.request(set).await?;
            show(&state)?;
            return match state.problem {
                Some(why) => Err(Stop::Failed(why)),
                None => Ok(()),
            };
        }
        GatewayCmd::Off => {
            let set = SetGateway {
                enabled: false,
                address: None,
                port: None,
                advertise: None,
            };
            client.request(set).await?
        }
    };
    show(&state)
}

fn show(state: &GatewayState) -> Result<(), Stop> {
    let listening = match (state.enabled, state.listening) {
        (false, _) => "off",
        (true, true) => "listening",
        (true, false) => "not listening",
    };
    out(&format!(
        "gateway\t{listening}\t{}\t{}\t{}\t{}\t{}",
        state.address.as_deref().unwrap_or("-"),
        state.port,
        state.advertise.as_deref().map_or_else(|| "-".into(), field),
        state.connected,
        state.fingerprint.as_deref().unwrap_or("-"),
    ))?;
    match &state.problem {
        Some(why) => out(&format!("problem\t{}", field(why))),
        None => Ok(()),
    }
}

pub(crate) async fn pair(client: &Client) -> Result<(), Stop> {
    let daemon = client.request(GetDaemon {}).await?;
    if daemon.settings().run_without_sandbox {
        out(
            "warning\tagents run without a sandbox, so whoever holds a paired phone can have them do anything you can on this machine",
        )?;
    }
    let offer = client.request(PairGateway {}).await?;
    let code = QrCode::new(offer.uri.expose()).map_err(|e| Stop::Failed(e.to_string()))?;
    let (before, after) = if std::io::stdout().is_terminal() {
        ("\x1b[30;107m", "\x1b[0m")
    } else {
        ("", "")
    };
    for line in code.render::<Dense1x2>().build().lines() {
        out(&format!("{before}{line}{after}"))?;
    }
    out(offer.uri.expose())?;
    out(&format!(
        "expires\t{}",
        words::moment(Timestamp::from_millis(offer.expires_at))
    ))
}

pub(crate) async fn devices(client: &Client) -> Result<(), Stop> {
    for device in client.request(ListDevices {}).await?.devices {
        out(&format!(
            "{}\t{}\t{}\t{}",
            device.device,
            field(&device.name),
            words::moment(device.paired_at),
            if device.connected { "connected" } else { "-" },
        ))?;
    }
    Ok(())
}

pub(crate) async fn revoke(client: &Client, device: DeviceId) -> Result<(), Stop> {
    client.request(RevokeDevice { device }).await?;
    out(&format!("{device}\trevoked"))
}
