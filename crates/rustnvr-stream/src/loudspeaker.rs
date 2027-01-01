//! The loudspeaker of a camera, whichever way it takes sound: the ONVIF
//! backchannel ([`crate::backchannel`]) first, else the protocol of Reolink.

use crate::backchannel::{self, Backchannel, BackchannelError};
use crate::reolink::{self, ReolinkTalk};
use rustnvr_core::RtspTarget;
use std::time::Duration;

/// An open loudspeaker: [`Loudspeaker::send`] the sound, then
/// [`Loudspeaker::close`] it (dropping it closes the connection too).
#[derive(Debug)]
pub struct Loudspeaker(Way);

#[derive(Debug)]
enum Way {
    Onvif(Box<Backchannel>),
    Reolink(Box<ReolinkTalk>),
}

/// Whether the camera of `target` has a loudspeaker RustNVR can use: the name
/// of the sound it takes. No sound is sent.
pub async fn check(
    target: &RtspTarget,
    timeout: Duration,
) -> Result<&'static str, BackchannelError> {
    let onvif = match backchannel::offer(target, timeout).await {
        Ok(offer) => return Ok(offer.law.name()),
        Err(e) => e,
    };
    if another_way(&onvif) && reolink::available(target, timeout).await? {
        return Ok(reolink::CODEC);
    }
    Err(onvif)
}

/// Whether to try something else than ONVIF after this error: the camera
/// answers, but takes no sound that way. Not when it is unreachable or
/// refuses the password (it would be refused twice).
fn another_way(error: &BackchannelError) -> bool {
    match error {
        BackchannelError::NotOffered | BackchannelError::Unsupported(_) => true,
        BackchannelError::Status { status, .. } => *status != 401,
        _ => false,
    }
}

impl Loudspeaker {
    /// Opens the loudspeaker of the camera of `target`. Each step waits
    /// `timeout` at most.
    pub async fn open(target: &RtspTarget, timeout: Duration) -> Result<Self, BackchannelError> {
        let onvif = match Backchannel::open(target, timeout).await {
            Ok(back) => return Ok(Self(Way::Onvif(Box::new(back)))),
            Err(e) => e,
        };
        if another_way(&onvif)
            && let Some(talk) = ReolinkTalk::open(target, timeout).await?
        {
            return Ok(Self(Way::Reolink(Box::new(talk))));
        }
        Err(onvif)
    }

    /// The sound the camera takes, for the interface and the logs.
    pub fn codec(&self) -> &'static str {
        match &self.0 {
            Way::Onvif(back) => back.offer().law.name(),
            Way::Reolink(_) => reolink::CODEC,
        }
    }

    /// Sends 16-bit mono samples at 8 kHz ([`backchannel::RATE`]).
    pub async fn send(&mut self, samples: &[i16]) -> Result<(), BackchannelError> {
        match &mut self.0 {
            Way::Onvif(back) => back.send(samples).await,
            Way::Reolink(talk) => talk.send(samples).await,
        }
    }

    /// Ends the sound and closes the connection.
    pub async fn close(self) {
        match self.0 {
            Way::Onvif(back) => back.close().await,
            Way::Reolink(talk) => talk.close().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_way_is_tried_only_when_the_camera_answers() {
        let status = |status| BackchannelError::Status {
            method: "DESCRIBE",
            status,
        };
        assert!(another_way(&BackchannelError::NotOffered));
        assert!(another_way(&status(551)));
        assert!(!another_way(&status(401)), "wrong password: not twice");
        assert!(!another_way(&BackchannelError::Timeout("connection")));
    }
}
