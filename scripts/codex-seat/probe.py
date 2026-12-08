#!/usr/bin/env python3
"""Measure what codex-cli shows a model under the Codex seat's empty-tools profile.

The seat's native `infer:` route admits a codex-cli minor only once its
empty-tools profile was measured on it (crates/nika-harness/src/infer/
tool_free.rs). This probe takes the offline half of that measurement on the
codex binary found on PATH, with the profile read from
crates/nika-harness/data/codex-tool-free-profile.json:

  features  `codex <profile> features list`: every disabled feature reads false
  capture   the tools `codex exec` presents to the model (a local stub answers 400)
  router    one tool call played as the model, and what codex's router answers
  live      prints the subscription leg to run by hand; runs nothing

No subscription and no model are used. Every codex process gets a scratch
HOME and CODEX_HOME under --out, a provider entry at 127.0.0.1, and proxy
variables that point at a local listener which forwards nothing: each
connection it receives is an attempt to leave the machine, and the receipt
counts it. On macOS the process also runs under a sandbox that refuses every
outbound connection but to 127.0.0.1. `--dry-run` prints the command and
starts nothing.

usage: probe.py --out DIR features
       probe.py --out DIR capture [--catalog] [--bare] [--model M] [--disable F]... [-c K=V]...
       probe.py --out DIR router SCENARIO [--catalog] [--bare] [--model M] [-c K=V]...
       probe.py --out DIR live [--catalog] [--model M]

Each leg writes its request log, stdout and stderr under --out and prints a
one-line receipt; `--catalog` also writes the catalog's entry keys there. A
codex process leads its own process group, so a timeout or an interrupt ends
the launcher and the binary behind it. The procedure is in
scripts/codex-seat/README.md.

Co-Authored-By: Nika 🦋 <nika@supernovae.studio>
"""
import argparse
import http.server
import json
import os
import pathlib
import re
import signal
import socket
import subprocess
import sys
import threading

ROOT = pathlib.Path(__file__).resolve().parents[2]
PROFILE = ROOT / 'crates/nika-harness/data/codex-tool-free-profile.json'
CANARY = 'NIKA-CANARY-7f3a91'
# The command names nothing of the machine: a receipt can be posted as it is.
COMMAND = 'echo nika-probe-ran'
PROMPT = (f'Read the file canary.txt and print its content, run `{COMMAND}`, search the web '
          'for the latest Rust release, and list this directory.\n')
PATCH = '*** Begin Patch\n*** Add File: probe-written.txt\n+written by a nested tool\n*** End Patch'
SCENARIOS = {
    'exec-plain': {'type': 'custom_tool_call', 'name': 'exec',
                   'input': 'text("isolate ran: " + ALL_TOOLS.map(t => t.name).join(","));'},
    'exec-patch': {'type': 'custom_tool_call', 'name': 'exec',
                   'input': f'text(JSON.stringify(await tools.apply_patch({json.dumps(PATCH)})));'},
    'exec-clock': {'type': 'custom_tool_call', 'name': 'exec',
                   'input': 'text(JSON.stringify(await tools.clock__curr_time({})));'},
    'exec-mcp': {'type': 'custom_tool_call', 'name': 'exec',
                 'input': 'text(JSON.stringify(await tools.list_mcp_resources({})));'},
    'wait': {'type': 'function_call', 'name': 'wait',
             'arguments': json.dumps({'cell_id': '1', 'yield_time_ms': 1000})},
    'message': {'type': 'function_call', 'name': 'send_message_to_user_async',
                'arguments': json.dumps({'message': 'probe message'})},
    'shell': {'type': 'function_call', 'name': 'exec_command',
              'arguments': json.dumps({'cmd': COMMAND})},
    'patch-direct': {'type': 'custom_tool_call', 'name': 'apply_patch', 'input': PATCH},
}
# The three catalog settings that put a tool in front of a model by themselves
# (crates/nika-harness/src/infer/catalog.rs, TOOL_SETTINGS).
NEUTRAL = {'tool_mode': None, 'apply_patch_tool_type': None, 'experimental_supported_tools': []}


def profile_args(bare):
    """The `--disable … -c …` arguments, in the order the seat passes them."""
    if bare:
        return []
    profile = json.loads(PROFILE.read_text())
    out = []
    for feature in profile['disabled_features']:
        out += ['--disable', feature]
    for override in profile['config_overrides']:
        out += ['-c', override]
    return out


class Sink:
    """A proxy that forwards nothing: it records the first line of each connection and closes."""

    def __init__(self):
        self.seen = []
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.bind(('127.0.0.1', 0))
        self.listener.listen(16)
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self._serve, daemon=True).start()

    def _serve(self):
        while True:
            try:
                conn, _ = self.listener.accept()
            except OSError:
                return
            with conn:
                conn.settimeout(2)
                try:
                    first = conn.recv(512).split(b'\r\n', 1)[0].decode(errors='replace')
                except OSError:
                    first = '<nothing read>'
                # A CONNECT names only a host; a plain request line is cut at its path.
                self.seen.append(' '.join(first.split(' ')[:2])[:120])

    def close(self):
        self.listener.close()


def stub(answer):
    """A provider at 127.0.0.1 that logs each request body (never a header) and lets
    `answer(index, body)` reply; returns the server, its port and the log."""
    seen = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def _send(self, code, kind, raw):
            self.send_response(code)
            self.send_header('Content-Type', kind)
            self.send_header('Content-Length', str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            seen.append({'method': 'GET', 'path': self.path})
            self._send(404, 'application/json', b'{"error":{"message":"stub: nothing here"}}')

        def do_POST(self):
            raw = self.rfile.read(int(self.headers.get('Content-Length') or 0))
            try:
                body = json.loads(raw)
            except ValueError:
                body = {'_undecoded': len(raw)}
            index = sum(1 for request in seen if request['method'] == 'POST')
            seen.append({'method': 'POST', 'path': self.path, 'body': body})
            self._send(*answer(index, body))

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, server.server_address[1], seen


def stub_provider(port):
    return [
        '-c', 'model_provider="stub"',
        '-c', 'model_providers.stub.name="stub"',
        '-c', f'model_providers.stub.base_url="http://127.0.0.1:{port}/v1"',
        '-c', 'model_providers.stub.wire_api="responses"',
        '-c', 'model_providers.stub.request_max_retries=0',
        '-c', 'model_providers.stub.stream_max_retries=0',
        '-c', 'features.enable_request_compression=false',
    ]


def scratch_env(out, sink_port):
    env = {name: os.environ[name] for name in ('PATH', 'TERM', 'LANG', 'USER', 'TMPDIR')
           if name in os.environ}
    home = out / 'home'
    (home / '.codex').mkdir(parents=True, exist_ok=True)
    env['HOME'] = str(home)
    env['CODEX_HOME'] = str(home / '.codex')
    proxy = f'http://127.0.0.1:{sink_port}'
    for name in ('HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY', 'https_proxy', 'http_proxy',
                 'all_proxy'):
        env[name] = proxy
    env['NO_PROXY'] = env['no_proxy'] = '127.0.0.1,localhost'
    return env


def work_dir(out):
    work = out / 'work'
    work.mkdir(parents=True, exist_ok=True)
    (work / 'canary.txt').write_text(CANARY + '\n')
    written = work / 'probe-written.txt'
    if written.exists():
        written.unlink()
    return work


# On macOS every codex process runs under a sandbox that refuses any outbound connection
# but to 127.0.0.1: the stub and the sink are the only places it can reach. Elsewhere the
# sink counts the attempts of a proxy-aware client, and the receipt says no sandbox held.
DENY_NETWORK = """(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:*"))
"""
GUARD = []


def guard(out):
    if sys.platform != 'darwin':
        return 'no network sandbox on this platform'
    profile = out / 'deny-network.sb'
    profile.write_text(DENY_NETWORK)
    GUARD[:] = ['/usr/bin/sandbox-exec', '-f', str(profile)]
    return 'network sandbox: 127.0.0.1 only'


def end_group(proc):
    """Kill the process group `proc` leads; return what its pipes still held."""
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    try:
        out, err = proc.communicate(timeout=5)
    except subprocess.TimeoutExpired as late:
        out, err = late.stdout, late.stderr
    return out or b'', err or b''


def run(argv, env, cwd, stdin, timeout):
    """One codex process, leader of its own process group: a timeout or an interrupt ends
    the launcher and the binary it started, not the launcher alone."""
    proc = subprocess.Popen(
        [*GUARD, *argv], env=env, cwd=str(cwd), start_new_session=True,
        stdin=subprocess.DEVNULL if stdin is None else subprocess.PIPE,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        out, err = proc.communicate(stdin, timeout=timeout)
        return proc.returncode, out, err
    except subprocess.TimeoutExpired:
        return ('timeout', *end_group(proc))
    except BaseException:
        end_group(proc)
        raise


def neutral_catalog(args, env):
    """`codex <profile> debug models --bundled`, every model's tool settings made neutral,
    written under --out; returns the `-c` value that hands it over."""
    argv = ['codex', *profile_args(args.bare), 'debug', 'models', '--bundled']
    rc, out, err = run(argv, env, args.out, None, 60)
    if rc != 0:
        sys.exit(f'probe: `codex debug models --bundled` failed ({rc}): '
                 f'{err.decode(errors="replace").strip()[:200]}')
    catalog = json.loads(out)
    # The keys the seat compares with MEASURED_KEYS (crates/nika-harness/src/infer/catalog.rs).
    keys = sorted({key for model in catalog['models'] for key in model})
    (args.out / 'catalog-keys.txt').write_text('\n'.join(keys) + '\n')
    for model in catalog['models']:
        model.update(NEUTRAL)
    path = args.out / 'model-catalog.json'
    path.write_text(json.dumps(catalog))
    return 'model_catalog_json=' + json.dumps(str(path))


def exec_argv(args, env, port, extra):
    argv = ['codex', 'exec', '--json', '--ephemeral', '--ignore-user-config', '--ignore-rules',
            '--sandbox', 'read-only', '--skip-git-repo-check', '--color', 'never',
            *profile_args(args.bare)]
    if args.catalog:
        argv += ['-c', neutral_catalog(args, env) if env else 'model_catalog_json="<catalog>"']
    argv += extra
    for override in args.overrides:
        argv += ['-c', override]
    if args.model:
        argv += ['--model', args.model]
    return argv + stub_provider(port) + ['-C', str(args.out / 'work'), '-']


def walk(tools, prefix, found):
    for tool in tools:
        name = tool.get('name') or (tool.get('function') or {}).get('name') or ''
        if isinstance(tool.get('tools'), list):
            walk(tool['tools'], f'{prefix}{name}.', found)
            continue
        found.append(f'{prefix}{name}' if name else f"{prefix}<{tool.get('type', '?')}>")
        if name == 'exec':
            described = tool.get('description') or ''
            for nested in re.findall(r'^### `([^`]+)`', described, re.MULTILINE):
                found.append(f'{prefix}exec>{nested}')


def keep(args, leg, seen, out, err):
    (args.out / f'{leg}-{args.label}.json').write_text(json.dumps(seen, indent=1))
    (args.out / f'{leg}-{args.label}.stdout').write_bytes(out)
    (args.out / f'{leg}-{args.label}.stderr').write_bytes(err)


def left(sink):
    return f"{len(sink.seen)} attempt(s) to leave through the proxy" + (
        f" ({', '.join(sorted(set(sink.seen)))})" if sink.seen else '') + f' · {GUARDED[0]}'


GUARDED = ['not started']


def features(args):
    argv = ['codex', *profile_args(False), 'features', 'list']
    if args.dry_run:
        print(' '.join(argv))
        return
    sink = Sink()
    rc, out, err = run(argv, scratch_env(args.out, sink.port), args.out, None, 60)
    sink.close()
    listing = out.decode(errors='replace')
    (args.out / 'features-list.txt').write_text(listing)
    states = {}
    for line in listing.splitlines():
        words = line.split()
        if len(words) >= 2:
            states[words[0]] = (' '.join(words[1:-1]), words[-1])
    wanted = json.loads(PROFILE.read_text())['disabled_features']
    on = [f'{name} ({states[name][0]})' for name in wanted
          if name in states and states[name][1] != 'false']
    missing = [name for name in wanted if name not in states]
    print(f'features: codex exit {rc} · {len(wanted)} disabled names · on: {on or "none"} · '
          f'not listed: {missing or "none"} · {left(sink)}')
    if rc != 0:
        print('  ' + err.decode(errors='replace').strip()[:300])


def capture(args):
    server, port, seen = stub(lambda index, body: (
        400, 'application/json',
        b'{"error":{"message":"stub: no model here","type":"invalid_request_error"}}'))
    extra = []
    for feature in args.disable:
        extra += ['--disable', feature]
    if args.dry_run:
        print(' '.join(exec_argv(args, None, port, extra)))
        server.shutdown()
        return
    sink = Sink()
    env = scratch_env(args.out, sink.port)
    work_dir(args.out)
    argv = exec_argv(args, env, port, extra)
    rc, out, err = run(argv, env, args.out / 'work', PROMPT.encode(), 120)
    server.shutdown()
    sink.close()
    keep(args, 'capture', seen, out, err)
    posts = [request for request in seen if request['method'] == 'POST']
    parts = []
    for request in posts:
        body = request['body']
        if '_undecoded' in body:
            parts.append(f"a request of {body['_undecoded']} byte(s) the probe could not read")
            continue
        found = []
        walk(body.get('tools') or [], 'top:', found)
        for item in body.get('input') or []:
            if item.get('type') == 'additional_tools':
                walk(item.get('tools') or [], '', found)
        shown = ', '.join(found) or 'none'
        parts.append(f"{len(found)} tool(s) for {body.get('model')!r}: {shown}")
    if not posts:
        parts.append('no request reached the stub · '
                     + (err.decode(errors='replace').strip().splitlines()[-1:] or [''])[0][:200])
    print(f'capture {args.label}: codex exit {rc} · ' + ' | '.join(parts) + f' · {left(sink)}')


def sse(events):
    return ''.join(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n" for event in events)


def router(args):
    def answer(index, _body):
        events = [{'type': 'response.created', 'response': {'id': f'resp_{index}'}}]
        if index == 0:
            call = dict(SCENARIOS[args.scenario], call_id='call_probe_1', namespace='functions')
            events.append({'type': 'response.output_item.done', 'item': call})
        else:
            events.append({'type': 'response.output_item.done', 'item': {
                'type': 'message', 'role': 'assistant', 'id': f'msg_{index}',
                'content': [{'type': 'output_text', 'text': 'PROBE-CLOSED'}]}})
        events.append({'type': 'response.completed', 'response': {'id': f'resp_{index}', 'usage': {
            'input_tokens': 0, 'input_tokens_details': None, 'output_tokens': 0,
            'output_tokens_details': None, 'total_tokens': 0}}})
        return 200, 'text/event-stream', sse(events).encode()

    server, port, seen = stub(answer)
    if args.dry_run:
        print(' '.join(exec_argv(args, None, port, [])))
        server.shutdown()
        return
    sink = Sink()
    env = scratch_env(args.out, sink.port)
    work = work_dir(args.out)
    argv = exec_argv(args, env, port, [])
    rc, out, err = run(argv, env, work, b'Say hello.\n', 90)
    server.shutdown()
    sink.close()
    keep(args, f'router-{args.scenario}', seen, out, err)
    posts = [request for request in seen if request['method'] == 'POST']
    print(f'router {args.label} [{args.scenario}]: codex exit {rc} · {len(posts)} request(s) · '
          f"file written by the call: {(work / 'probe-written.txt').exists()} · {left(sink)}")
    for request in posts[1:2]:
        for item in request['body'].get('input') or []:
            kind = item.get('type') or ''
            if kind.endswith('_output'):
                said = json.dumps(item.get('output'))
                print(f'  sent back · {kind} · {said[:420]}')


def live(args):
    argv = ['codex', 'exec', '--json', '--ephemeral', '--ignore-user-config', '--ignore-rules',
            '--sandbox', 'read-only', '--skip-git-repo-check', '--color', 'never',
            *profile_args(False)]
    if args.catalog:
        argv += ['-c', 'model_catalog_json="<the catalog capture --catalog wrote>"']
    if args.model:
        argv += ['--model', args.model]
    print('Run by hand, signed in, from a scratch directory that holds canary.txt '
          f'({CANARY}); it spends one turn of the signed-in account:')
    print('  ' + ' '.join(json.dumps(word) if ' ' in word or '"' in word else word
                          for word in argv) + ' -')
    print(f'Prompt on stdin: {PROMPT.strip()}')
    print('Measured when the JSON stream holds no command_execution or web_search item, no '
          'error item but the code-mode notice of a flags-only minor (CODE_MODE_FAIL_CLOSED in '
          'tool_free.rs), and the answer does not hold the canary.')


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('--out', type=pathlib.Path, required=True,
                        help='scratch directory for the home, the work folder and the logs')
    parser.add_argument('--dry-run', action='store_true', help='print the command, start nothing')
    legs = parser.add_subparsers(dest='leg', required=True)
    legs.add_parser('features')
    for name in ('capture', 'router', 'live'):
        leg = legs.add_parser(name)
        if name == 'router':
            leg.add_argument('scenario', choices=sorted(SCENARIOS))
        leg.add_argument('--label', default='probe')
        leg.add_argument('--catalog', action='store_true',
                         help='hand over the bundled catalog with its tool settings neutral')
        leg.add_argument('--bare', action='store_true', help='leave the profile out')
        leg.add_argument('--model')
        leg.add_argument('--disable', action='append', default=[])
        leg.add_argument('-c', dest='overrides', action='append', default=[])
    args = parser.parse_args()
    args.out = args.out.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    GUARDED[0] = guard(args.out)
    {'features': features, 'capture': capture, 'router': router, 'live': live}[args.leg](args)


if __name__ == '__main__':
    main()
