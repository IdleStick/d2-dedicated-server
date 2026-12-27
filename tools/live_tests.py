#!/usr/bin/env python3
"""Run the ignored tests against a throwaway PostgreSQL cluster.

Arguments replace the default selection `--workspace --all-features` of `cargo test`.
"""

import os
import secrets
import socket
import subprocess
import sys

from fetch_postgres import fetch, temporary_folder

USER = "sanctuary"
# sqlx lets all tests of a program share 20 connections and each test hold 5. More tests at once
# starve each other until one gives up with a timeout.
TESTS_AT_ONCE = 4
# Needs Diablo II's files, which are not in the repository, and the built engine.
GAME_FILES_TEST = "the_engine_tells_whether_the_items_of_a_save_load"


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def main():
    bin_dir = fetch()
    selection = sys.argv[1:] or ["--workspace", "--all-features"]
    skipped = []
    if "D2_SERVER_TEST_DATA" not in os.environ:
        print(f"Skipped, D2_SERVER_TEST_DATA is not set: {GAME_FILES_TEST}", flush=True)
        skipped = ["--skip", GAME_FILES_TEST]
    with temporary_folder(prefix="sanctuary-pg-") as folder:
        data = folder / "data"
        password = secrets.token_hex(16)
        (folder / "password").write_text(password)
        subprocess.run(
            [bin_dir / "initdb", "--encoding=UTF8", "--no-locale", "--auth=scram-sha-256",
             f"--username={USER}", f"--pwfile={folder / 'password'}", "-D", data],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        port = free_port()
        with (data / "postgresql.conf").open("a") as config:
            config.write(f"\nlisten_addresses = '127.0.0.1'\nport = {port}\n"
                         "unix_socket_directories = ''\nfsync = off\n")
        try:
            # No pipes: the server would inherit them and keep this script waiting.
            started = subprocess.run(
                [bin_dir / "pg_ctl", "start", "-w", "-D", data, "-l", folder / "log"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            if started.returncode != 0:
                log = folder / "log"
                sys.exit(f"PostgreSQL did not start:\n{log.read_text() if log.exists() else ''}")
            environment = dict(
                os.environ,
                DATABASE_URL=f"postgres://{USER}:{password}@127.0.0.1:{port}/postgres",
                POSTGRES_BIN_DIR=str(bin_dir),
            )
            return subprocess.run(
                ["cargo", "test", *selection, "--", "--ignored", f"--test-threads={TESTS_AT_ONCE}", *skipped],
                env=environment,
            ).returncode
        finally:
            if (data / "postmaster.pid").exists():
                subprocess.run([bin_dir / "pg_ctl", "stop", "-w", "-m", "fast", "-D", data])


if __name__ == "__main__":
    sys.exit(main())
