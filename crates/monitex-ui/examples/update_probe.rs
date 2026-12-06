//! Diagnóstico del actualizador: consulta GitHub y opcionalmente aplica.
//!
//! `MONITEX_APPLY=1 cargo run -p monitex-ui --example update_probe -- 0.0.1`
//! (probar en una copia del binario: el actualizador reemplaza el ejecutable).

#[tokio::main]
async fn main() {
    let current = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "0.0.1".to_owned());
    match monitex_ui::update::check(&current).await {
        Ok(Some(info)) => {
            println!(
                "actualización disponible: {} ({}) digest={:?}",
                info.version, info.asset, info.digest
            );
            if std::env::var_os("MONITEX_APPLY").is_some() {
                match monitex_ui::update::install(&info).await {
                    Ok(outcome) => println!("instalación: {outcome:?}"),
                    Err(error) => println!("error: {error}"),
                }
            }
        }
        Ok(None) => println!("sin actualizaciones"),
        Err(error) => println!("error consultando: {error}"),
    }
}
