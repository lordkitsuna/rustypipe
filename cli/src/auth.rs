//! The commands to log in and out

use std::fs;
use std::io;
use std::path::PathBuf;

use owo_colors::OwoColorize;
use rustypipe::client::RustyPipe;
use rustypipe::error::Error;

use crate::output::terminal;

pub async fn login(
    rp: &RustyPipe,
    cookie: bool,
    cookies_txt: Option<PathBuf>,
) -> anyhow::Result<()> {
    if cookie || cookies_txt.is_some() {
        match rp.user_auth_check_cookie().await {
            Ok(_) => {
                println!("Already logged in.");
            }
            Err(Error::Auth(_)) => {
                let cookie_raw = if let Some(cookie_txt) = cookies_txt {
                    fs::read_to_string(cookie_txt)?
                } else {
                    println!("Enter cookie header or cookies.txt:");

                    // Read until 2 consecutive newlines
                    let mut line = String::new();
                    let mut last_len = 0;
                    let mut stop = 0;
                    while stop < 2 {
                        io::stdin().read_line(&mut line)?;
                        if line.len() <= last_len + 1 {
                            stop += 1;
                        } else {
                            stop = 0;
                        }
                        last_len = line.len();
                    }
                    line
                };

                if cookie_raw.contains('\t') {
                    rp.user_auth_set_cookie_txt(&cookie_raw).await?;
                } else {
                    rp.user_auth_set_cookie(cookie_raw.trim()).await?;
                }
                terminal::paintln!("{}", "Logged in.".green());
            }
            Err(e) => return Err(e.into()),
        }
    } else {
        match rp.user_auth_check_login().await {
            Ok(_) => {
                println!("Already logged in.");
            }
            Err(Error::Auth(_)) => {
                let device_code = rp.user_auth_get_code().await?;
                terminal::paintln!(
                    "Open {} and enter the following code:",
                    device_code.verification_url
                );
                terminal::paintln!("{}", device_code.user_code.blue());
                rp.user_auth_wait_for_login(&device_code).await?;
                terminal::paintln!("{}", "Logged in.".green());
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub async fn logout(rp: &RustyPipe, cookie: bool) -> anyhow::Result<()> {
    if cookie {
        rp.user_auth_remove_cookie().await?;
    } else {
        rp.user_auth_logout().await?;
    }
    terminal::paintln!("{}", "Logged out.".red());
    Ok(())
}
