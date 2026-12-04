"""Prepara un nodo observador del candidato de ensayo con una identidad local nueva."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from red import comet_version, configure_toml, save_json


GENESIS_SHA256 = "4e62379830b0c335366d186e20fa1217a308446f48517910c60ac0b58bf7e3a0"


def preparar(destino, peer, comet, port):
    if destino.exists():
        raise ValueError("El destino debe ser nuevo")
    match = re.fullmatch(r"[a-fA-F0-9]{40}@(\[[a-fA-F0-9:]+\]|[a-zA-Z0-9.-]+):(\d{1,5})", peer)
    if not match or not 1 <= int(match[2]) <= 65535 or not 1024 <= port <= 65533:
        raise ValueError("Comprueba el identificador del par, su dirección y los puertos")
    raw = (Path(__file__).parent / "evidencia/genesis-ensayo-rc1.json").read_bytes()
    if hashlib.sha256(raw).hexdigest() != GENESIS_SHA256:
        raise ValueError("Génesis de ensayo inesperado")
    genesis = json.loads(raw)
    comet_version(comet)
    with tempfile.TemporaryDirectory(dir=destino.parent) as work:
        home = Path(work) / "observador"
        subprocess.run([comet, "--home", str(home), "init"], check=True)
        (home / "config/genesis.json").write_bytes(raw)
        save_json(home / "config/azteca-chain.json", genesis["app_state"])
        configure_toml(home / "config/config.toml", {
            ("", "moniker"): "azteca-observador", ("", "log_level"): "error",
            ("", "proxy_app"): f"tcp://127.0.0.1:{port+2}",
            ("rpc", "laddr"): f"tcp://127.0.0.1:{port+1}", ("rpc", "unsafe"): False,
            ("p2p", "laddr"): f"tcp://127.0.0.1:{port}", ("p2p", "persistent_peers"): peer,
            ("p2p", "addr_book_strict"): False, ("p2p", "allow_duplicate_ip"): True,
            ("p2p", "pex"): False, ("consensus", "timeout_commit"): "30s",
        })
        save_json(home / "azteca-node.json", dict(genesis_sha256=GENESIS_SHA256,
                  abci_port=port+2, rpc_port=port+1, chain_id=genesis["chain_id"]))
        home.rename(destino)


if __name__ == "__main__":
    os.umask(0o077)
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--salida", type=Path, required=True)
    cli.add_argument("--par", required=True)
    cli.add_argument("--cometbft", default="cometbft")
    cli.add_argument("--puerto-base", type=int, default=55220)
    a = cli.parse_args()
    preparar(a.salida.resolve(), a.par, a.cometbft, a.puerto_base)
