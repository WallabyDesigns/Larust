"""Run matched reads on disposable loopback instances using local database tools."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time

from run import ROWS, server, request, load


@contextmanager
def instance(driver, tools):
    tools = tools.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        data = root / 'data'
        secret = secrets.token_hex(20)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        if driver == 'postgres':
            import psycopg
            password = root / "password"
            password.write_text(secret, encoding="ascii")
            subprocess.run([tools / "initdb.exe", "-D", data, "--no-locale", "-E", "UTF8",
                            "-U", "bench", "--auth=scram-sha-256", "--pwfile", password],
                           check=True, cwd=root, stdout=subprocess.DEVNULL)
            command = [tools / "postgres.exe", "-D", data, "-h", "127.0.0.1", "-p", str(port)]
            url = f"postgres://bench:{secret}@127.0.0.1:{port}/postgres"
        else:
            subprocess.run([tools / "mysql_install_db.exe", f"--datadir={data}", f"--port={port}",
                            f"--password={secret}", "--silent"], check=True, cwd=root)
            command = [tools / "mysqld.exe", "--no-defaults", f"--datadir={data}", f"--port={port}",
                       "--bind-address=127.0.0.1", "--console"]
            url = f"mysql://bench:{secret}@127.0.0.1:{port}/bench"

            def mysql(program, *args, **kwargs):
                subprocess.run([tools / (program + ".exe"), "--no-defaults", "-uroot", "-h127.0.0.1",
                                f"-P{port}", *args], check=True, cwd=root,
                               env=dict(os.environ, MYSQL_PWD=secret), **kwargs)

        with (root / "db.log").open("wb") as log:
            proc = subprocess.Popen(command, cwd=root, stdout=log, stderr=log)
            try:
                for _ in range(400):
                    if proc.poll() is not None:
                        raise RuntimeError((root / "db.log").read_text(errors="replace")[-1200:])
                    try:
                        with socket.create_connection(("127.0.0.1", port), timeout=.2):
                            break
                    except OSError:
                        time.sleep(.05)
                else:
                    raise RuntimeError("DB startup timed out")
                ddl = ("CREATE TABLE posts (id BIGINT PRIMARY KEY, user_id BIGINT NOT NULL,"
                       "title VARCHAR(255) NOT NULL, content VARCHAR(1000) NOT NULL)")
                if driver == "postgres":
                    with psycopg.connect(url) as conn:
                        conn.execute(ddl)
                        conn.cursor().executemany("INSERT INTO posts VALUES (%s,%s,%s,%s)",
                                                  [tuple(r.values()) for r in ROWS])
                else:
                    values = ",".join(f"({r['id']},1,'Bench post {i}',"
                                      f"'<p>Benchmark seed content for post {i}.</p>')"
                                      for i, r in enumerate(ROWS))
                    mysql("mysql", input=("CREATE DATABASE bench; USE bench; " + ddl +
                          "; INSERT INTO posts VALUES " + values +
                          f"; CREATE USER 'bench'@'127.0.0.1' IDENTIFIED BY '{secret}';"
                          "GRANT SELECT ON bench.* TO 'bench'@'127.0.0.1';").encode())
                yield url
            finally:
                if proc.poll() is None:
                    try:
                        if driver == "postgres":
                            subprocess.run([tools / "pg_ctl.exe", "-D", data, "-m", "fast", "stop"],
                                           cwd=root, timeout=20, stdout=subprocess.DEVNULL)
                        else:
                            mysql("mysqladmin", "shutdown", timeout=20)
                        proc.wait(timeout=10)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                            proc.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("driver", choices=["postgres", "mysql"])
    parser.add_argument("tools", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--seconds", type=int, default=5)
    args = parser.parse_args()
    if not __debug__:
        parser.error("validation requires Python assertions")
    with instance(args.driver, args.tools) as db, args.output.open("x", encoding="utf8") as out:
        for i in range(args.rounds):
            apps = ["larust", "laravel"]
            if i % 2:
                apps.reverse()
            for app in apps:
                with server(app, database=db) as (base, _):
                    url = base + "posts"
                    assert request(url) == (ROWS, 10177)
                    warm = load(url, 50, count=500)
                    assert warm["statusCodeDistribution"] == {"200": 500}
                    result = load(url, 50, duration=args.seconds)
                    codes = result["statusCodeDistribution"]
                    assert not result["errorDistribution"] and set(codes) == {"200"}
                    assert result["summary"]["totalData"] == codes["200"] * 10177
                    assert request(url) == (ROWS, 10177)
                    rate = codes["200"] / result["summary"]["total"]
                    row = dict(framework=app, case=args.driver, clients=50, seconds=args.seconds,
                               round=i+1, http_200_per_second=rate, oha=result)
                    print(json.dumps(row), file=out, flush=True)
                    print(app, args.driver, i+1, round(rate), flush=True)


if __name__ == "__main__":
    main()
