use std::io::IsTerminal;

use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;
use x100_client::{Client, words};
use x100_core::id::DeviceId;
use x100_core::time::Timestamp;
use x100_proto::{
    ComputerInfo, GatewayState, GetDaemon, GetGateway, InviteComputer, LinkComputer, ListComputers,
    ListDevices, PairGateway, RevokeDevice, Secret, SetGateway, UnlinkComputer,
};

use crate::args::{ComputersCmd, GatewayCmd};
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
    warn_without_sandbox(client, "whoever holds a paired phone").await?;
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
    out(&expires(offer.expires_at))
}

fn expires(at: u64) -> String {
    format!("expires\t{}", words::moment(Timestamp::from_millis(at)))
}

async fn warn_without_sandbox(client: &Client, who: &str) -> Result<(), Stop> {
    let daemon = client.request(GetDaemon {}).await?;
    if !daemon.settings().run_without_sandbox {
        return Ok(());
    }
    out(&format!(
        "warning\tagents run without a sandbox, so {who} can have them do anything you can on this machine"
    ))
}

pub(crate) async fn computers(client: &Client, what: ComputersCmd) -> Result<(), Stop> {
    match what {
        ComputersCmd::List => {
            for computer in client.request(ListComputers {}).await?.computers {
                out(&line(&computer))?;
            }
            Ok(())
        }
        ComputersCmd::Invite => {
            warn_without_sandbox(client, "whoever uses the other computer").await?;
            let offer = client.request(InviteComputer {}).await?;
            out(offer.uri.expose())?;
            out(&expires(offer.expires_at))
        }
        ComputersCmd::Link(code) => {
            warn_without_sandbox(client, "whoever uses the other computer").await?;
            let code = Secret::new(code);
            let linked = client.request(LinkComputer { code }).await?;
            out(&format!(
                "{}\t{}\tlinked",
                linked.computer,
                field(&linked.name)
            ))
        }
        ComputersCmd::Unlink(which) => unlink(client, &which).await,
    }
}

fn line(computer: &ComputerInfo) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}",
        computer.computer,
        field(&computer.name),
        if computer.reachable {
            "reachable"
        } else {
            "not reachable"
        },
        computer.gateway,
        computer
            .problem
            .as_deref()
            .map_or_else(|| "-".into(), field),
    )
}

async fn unlink(client: &Client, which: &str) -> Result<(), Stop> {
    let mut found = client.request(ListComputers {}).await?.computers;
    found.retain(|c| c.computer.to_string() == which || c.name == which);
    let [computer] = found.as_slice() else {
        return Err(Stop::Failed(if found.is_empty() {
            format!("no linked computer {which}")
        } else {
            format!("more than one linked computer is named {which}: give its id")
        }));
    };
    let computer = computer.computer;
    client.request(UnlinkComputer { computer }).await?;
    out(&format!("{computer}\tunlinked"))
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
    let revoked = client.request(RevokeDevice { device }).await?;
    out(&format!("{device}\trevoked"))?;
    for computer in revoked.still_accepted_on {
        out(&format!(
            "warning\t{} has not confirmed this and may still let the phone in until it next reaches this computer: to stop that now, revoke the phone on it too, as `x100 devices` lists it there",
            field(&computer)
        ))?;
    }
    Ok(())
}
