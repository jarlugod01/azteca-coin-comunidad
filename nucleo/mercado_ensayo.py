"""Mercado local de ensayo. Saldos ficticios en AZT enteros y centavos MXN."""
import argparse
from contextlib import closing
from datetime import datetime, timezone
from pathlib import Path
import sqlite3
import time


def abrir(path):
    db = sqlite3.connect(path, timeout=10)
    db.row_factory = sqlite3.Row
    return db


def iniciar(db):
    db.executescript("""
    CREATE TABLE IF NOT EXISTS cuentas (
        nombre TEXT PRIMARY KEY, azt INTEGER NOT NULL CHECK(azt>=0),
        centavos INTEGER NOT NULL CHECK(centavos>=0));
    CREATE TABLE IF NOT EXISTS ordenes (
        id INTEGER PRIMARY KEY, cuenta TEXT NOT NULL, lado TEXT NOT NULL,
        resto INTEGER NOT NULL, precio INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS cruces (
        id INTEGER PRIMARY KEY, compra INTEGER NOT NULL, venta INTEGER NOT NULL,
        volumen INTEGER NOT NULL, precio INTEGER NOT NULL, instante INTEGER NOT NULL);
    """)


def orden(db, cuenta, lado, cantidad, precio):
    if lado not in ("compra", "venta") or min(cantidad, precio) < 1 or cantidad * precio > 10**15:
        raise ValueError("Orden fuera de rango")
    with db:
        db.execute("BEGIN IMMEDIATE")
        if lado == "compra":
            cargo = cantidad * precio
            debit = db.execute("UPDATE cuentas SET centavos=centavos-? WHERE nombre=? AND centavos>=?",
                               (cargo, cuenta, cargo))
            ofertas = "SELECT * FROM ordenes WHERE lado='venta' AND resto>0 AND precio<=? ORDER BY precio,id"
        else:
            debit = db.execute("UPDATE cuentas SET azt=azt-? WHERE nombre=? AND azt>=?", (cantidad, cuenta, cantidad))
            ofertas = "SELECT * FROM ordenes WHERE lado='compra' AND resto>0 AND precio>=? ORDER BY precio DESC,id"
        if debit.rowcount != 1:
            raise ValueError("Cuenta inexistente o saldo disponible insuficiente")
        nueva = db.execute("INSERT INTO ordenes(cuenta,lado,resto,precio) VALUES(?,?,?,?)",
                           (cuenta, lado, cantidad, precio)).lastrowid
        resto = cantidad
        for previa in db.execute(ofertas, (precio,)).fetchall():
            if previa["cuenta"] == cuenta:
                raise ValueError("La orden cruzaría con una orden propia")
            volumen = min(resto, previa["resto"])
            cierre = previa["precio"]
            comprador, vendedor = (cuenta, previa["cuenta"]) if lado == "compra" else (previa["cuenta"], cuenta)
            compra, venta = (nueva, previa["id"]) if lado == "compra" else (previa["id"], nueva)
            mejora = volumen * (precio - cierre) if lado == "compra" else 0
            db.execute("UPDATE cuentas SET azt=azt+?, centavos=centavos+? WHERE nombre=?",
                       (volumen, mejora, comprador))
            db.execute("UPDATE cuentas SET centavos=centavos+? WHERE nombre=?", (volumen*cierre, vendedor))
            db.execute("UPDATE ordenes SET resto=resto-? WHERE id=?", (volumen, previa["id"]))
            db.execute("INSERT INTO cruces(compra,venta,volumen,precio,instante) VALUES(?,?,?,?,?)",
                       (compra, venta, volumen, cierre, int(time.time())))
            resto -= volumen
            if not resto:
                break
        db.execute("UPDATE ordenes SET resto=? WHERE id=?", (resto, nueva))
        return nueva


def referencia(path):
    # Una lectura consistente para el último cruce y el volumen móvil.
    with closing(sqlite3.connect(Path(path).resolve().as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("BEGIN")
        row = db.execute("SELECT precio,instante FROM cruces ORDER BY id DESC LIMIT 1").fetchone()
        if row is None:
            return None
        ahora = int(time.time())
        volumen = db.execute("SELECT coalesce(sum(volumen),0) FROM cruces WHERE instante BETWEEN ? AND ?",
                             (ahora - 86400, ahora)).fetchone()[0]
        return row[0], datetime.fromtimestamp(row[1], timezone.utc), volumen


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("archivo", type=Path)
    comandos = cli.add_subparsers(dest="accion", required=True)
    alta = comandos.add_parser("cuenta")
    alta.add_argument("nombre")
    alta.add_argument("azt", type=int)
    alta.add_argument("centavos", type=int)
    for lado in ("compra", "venta"):
        sub = comandos.add_parser(lado)
        sub.add_argument("nombre")
        sub.add_argument("azt", type=int)
        sub.add_argument("precio_centavos", type=int)
    comandos.add_parser("precio")
    a = cli.parse_args()
    if a.accion == "precio":
        print(referencia(a.archivo) or "Sin compraventas")
        return
    with closing(abrir(a.archivo)) as db:
        iniciar(db)
        if a.accion == "cuenta":
            if min(a.azt, a.centavos) < 0 or max(a.azt, a.centavos) > 10**15:
                cli.error("Saldo de ensayo fuera de rango")
            with db:
                db.execute("INSERT INTO cuentas VALUES(?,?,?)", (a.nombre, a.azt, a.centavos))
        else:
            print("Orden de ensayo", orden(db, a.nombre, a.accion, a.azt, a.precio_centavos))


if __name__ == "__main__":
    main()
