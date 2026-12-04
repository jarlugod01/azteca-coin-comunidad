"""Cartera de terminal de ensayo. Revisa, firma y envía una orden pagada en AZT."""
import argparse
import base64
from datetime import datetime, timezone
from decimal import Decimal, InvalidOperation
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen


UNIT = 100_000_000


def amount(text):
    if not re.fullmatch(r"[0-9]{1,12}(\.[0-9]{1,8})?", text):
        raise ValueError("El importe debe expresarse en AZT con hasta ocho decimales")
    whole, _, fraction = text.partition(".")
    units = int(whole) * UNIT + int(fraction.ljust(8, "0"))
    if not 0 < units < 2**64:
        raise ValueError("Importe fuera de rango")
    return units


def azt(units):
    return f"{units // UNIT}.{units % UNIT:08d}".rstrip("0").rstrip(".")


def mostrar_pares(price, mercado=None):
    import sqlite3
    from mercado_ensayo import referencia
    if price is not None:
        print(f"Referencia para la comisión de ensayo: {Decimal(price) / 100:.2f} MXN por AZT")
    else:
        print("Tarifa de arranque en AZT")
    try:
        trade = referencia(mercado) if mercado else None
    except (sqlite3.Error, OSError, OverflowError, ValueError):
        print("Referencia del mercado de ensayo no disponible")
        return
    if trade is None:
        print("AZT/MXN y AZT/USDT: sin cotización de mercado")
        return
    cents, timestamp, volume = trade
    pesos = Decimal(cents) / 100
    print(f"AZT/MXN: {pesos:.2f} MXN por AZT (último cruce simulado, {timestamp.isoformat()}); "
          f"volumen de ensayo en 24 h: {volume} AZT")
    if not 0 <= (datetime.now(timezone.utc) - timestamp).total_seconds() <= 300:
        print("Último cruce fuera de vigencia; AZT/USDT sin conversión actual")
        return
    try:
        with urlopen("https://api.bitso.com/v3/ticker/?book=usdt_mxn", timeout=3) as reply:
            result = json.load(reply)
        book = result["payload"]
        if result["success"] is not True or book["book"] != "usdt_mxn":
            raise ValueError("par incorrecto")
        stamp = datetime.fromisoformat(book["created_at"])
        age = (datetime.now(timezone.utc) - stamp).total_seconds()
        bid, ask = Decimal(book["bid"]), Decimal(book["ask"])
        if not (0 <= age <= 300 and bid.is_finite() and ask.is_finite() and 0 < bid <= ask):
            raise ValueError("referencia no vigente")
        estimate = pesos / ((bid + ask) / 2)
    except (OSError, ValueError, KeyError, TypeError, InvalidOperation):
        print("AZT/USDT: conversión no disponible")
        return
    print(f"AZT/USDT: ≈ {estimate:.8g} USDT por AZT (conversión de ensayo; "
          f"punto medio USDT/MXN de Bitso, {stamp.isoformat()})")


def run(args):
    def rpc(method, **params):
        body = json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)).encode()
        with urlopen(Request(args.endpoint, body, {"Content-Type": "application/json"}), timeout=10) as reply:
            data = json.load(reply)
        if "error" in data:
            raise ValueError(data["error"])
        return data["result"]

    def query(path):
        response = rpc("abci_query", path=path, data=args.origen.encode().hex(), prove=False)["response"]
        if int(response.get("code", 0)):
            raise ValueError(response.get("log", "Consulta rechazada"))
        return json.loads(base64.b64decode(response["value"]))

    payments = {}
    for address, text in args.pago:
        if not re.fullmatch(r"[0-9a-f]{64}", address) or address == args.origen:
            raise ValueError("Dirección de destino inválida")
        payments[address] = payments.get(address, 0) + amount(text)
    principal = sum(payments.values())
    items = [dict(recipient=r, amount=n) for r, n in payments.items()]
    with tempfile.TemporaryDirectory() as temp:
        order = Path(temp) / "orden.json"

        def preview():
            if rpc("status")["node_info"]["network"] != args.red:
                raise ValueError("El nodo pertenece a otra red")
            wallet = query("/balance")
            gas = query("/gas")
            if gas.get("asset") != "AZT":
                raise ValueError("Esta red requiere otra moneda para la comisión")
            price = gas["mxn_cents_per_azt"]
            body = dict(version="azt-batch-1" if len(items) > 1 else "azteca-0.2",
                        chain_id=args.red, sender=args.origen, **items[0], nonce=wallet["nonce"], signature="")
            if len(items) > 1:
                body["additional_payments"] = items[1:]
            order.write_text(json.dumps(body), encoding="utf-8")
            fee = int(subprocess.check_output([args.firmador, "quote-azt", str(gas["charge"]),
                                               "arranque" if price is None else str(price), order]))
            if principal + fee > wallet["balance_units"]:
                raise ValueError("Saldo insuficiente para el importe y la comisión")
            body["fee"] = dict(payer=args.origen, charge=fee, reserve=0, signature="")
            return body, price

        tx, price = preview()
        fee = tx["fee"]["charge"]
        print(f"Red {args.red}\nPaga {args.origen}")
        for address, n in payments.items():
            print(f"  {address}   {azt(n)} AZT")
        mostrar_pares(price, args.mercado_ensayo)
        if len(items) >= 5:
            print("Descuento por lote aplicado: 50 %")
        print(f"Importe: {azt(principal)} AZT\nComisión: {azt(fee)} AZT\nTotal: {azt(principal + fee)} AZT")
        if args.solo_consulta:
            return
        if input("Escribe ENVIAR para firmar y transmitir: ").strip() != "ENVIAR":
            print("Envío cancelado")
            return
        if preview() != (tx, price):
            raise ValueError("Cambió la cotización o la cuenta. Revisa una nueva orden.")
        order.write_text(json.dumps(tx), encoding="utf-8")
        for role in ("ed25519", "gas"):
            signed = subprocess.check_output([args.firmador, "sign", role, args.clave, order])
            order.write_bytes(signed)
        raw = signed.strip()
        digest = hashlib.sha256(raw).digest()
        response = rpc("broadcast_tx_sync", tx=base64.b64encode(raw).decode())
        if int(response.get("code", 0)):
            raise ValueError(response.get("log", "Orden rechazada"))
        print(f"Orden admitida: {digest.hex()}", flush=True)
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            try:
                receipt = rpc("tx", hash=base64.b64encode(digest).decode())
            except ValueError as error:
                if "not found" not in str(error).lower():
                    raise
            else:
                if int(receipt["tx_result"].get("code", 0)):
                    raise ValueError(receipt["tx_result"])
                print(f"Pago confirmado en bloque {receipt['height']}")
                return
            time.sleep(0.25)
        raise TimeoutError(f"Confirmación pendiente para {digest.hex()}")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for option in ("endpoint", "red", "origen", "firmador"):
        cli.add_argument("--" + option, required=True)
    cli.add_argument("--clave", type=Path)
    cli.add_argument("--pago", nargs=2, action="append", required=True, metavar=("DESTINO", "AZT"))
    cli.add_argument("--solo-consulta", action="store_true")
    cli.add_argument("--mercado-ensayo", type=Path, help="Libro local de compraventas simuladas AZT/MXN")
    args = cli.parse_args()
    if not args.solo_consulta and args.clave is None:
        cli.error("Indica --clave para firmar o --solo-consulta para ver el costo")
    run(args)
