"""Check the scale benchmark's reading of sim-bench and its launch folder."""

from contextlib import nullcontext
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

from tools import scale_bench, scale_bench_client

SIM_OUTPUT = """loaded battle30.map seed 0x5EED0001 in 1.0s: 32 houses (29 computer), 0 spawned, 404 live objects
simulation_tick_ms=22
worker_threads=4
progress tick=100 mean_ms=2.5 mobile=375 lost=29 new=0 objects_made=193 shots_live=0 live_objects=433
ticks=3000 total_s=90.00 mean_ms=30.00 p50_ms=29.00 p95_ms=40.00 max_ms=900.00
main_thread_cpu_mean_ms=25.00 p50_ms=24.00 p95_ms=33.00 max_ms=700.00
after_orders_mean_ms=31.50 (ticks 301..=3000)
measured ticks=2700 mean_ms=31.50 p50_ms=30.25 p95_ms=41.00 p99_ms=55.75 max_ms=120.00 process_cpu_ms=63.00 cores=2.00
live_objects start=404 end=21000
ares=off
final_hash=0123456789abcdef
idle_sleep asleep_now=10 visits_counted=20
battle fewest_mobile=19800 lost=27000 objects_made=510000
"""

FRAME_COST = {
    'draw_size': [1920, 1080], 'size_changes': 0,
    'last_frame': 900,
    'frame_ms': 12.5, 'draw_ms': 8.5, 'service_ms': 4, 'tick_ms': 10,
    'draw_p95_ms': 20, 'draw_p99_ms': 40,
    'tick_p95_ms': 20, 'tick_p99_ms': 40,
    'draw_wall_p95_ms': 20, 'draw_wall_p99_ms': 40,
    'present_p95_ms': 20, 'present_p99_ms': 40,
}


class ScaleBenchTests(unittest.TestCase):
    def run_sim(self, stdout, returncode=0, threads=4):
        done = mock.Mock(stdout=stdout, stderr='', returncode=returncode)
        with mock.patch.object(scale_bench.subprocess, 'run', return_value=done) as run:
            result = scale_bench.sim_run(Path('sim-bench'), Path('battle.map'), threads, ['--ticks', '3000'])
        return result, run.call_args.args[0]

    def test_a_run_reads_the_measured_window_and_the_battle(self):
        result, command = self.run_sim(SIM_OUTPUT)
        self.assertEqual(command, ['sim-bench', '--map', 'battle.map', '--scenario', 'battle',
                                   '--ticks', '3000', '--threads', '4'])
        self.assertEqual(
            (result['ticks'], result['mean_ms'], result['p50_ms'], result['p99_ms'], result['max_ms']),
            (2700, 31.5, 30.25, 55.75, 120.0))
        self.assertEqual((result['cores'], result['final_hash']), (2.0, '0123456789abcdef'))
        self.assertEqual((result['fewest_mobile'], result['lost'], result['objects_made']), (19800, 27000, 510000))
        # Every CPU thread: no --threads.
        _, command = self.run_sim(SIM_OUTPUT, threads=None)
        self.assertNotIn('--threads', command)

    def test_a_run_that_fails_or_reports_no_battle_is_an_error(self):
        with self.assertRaisesRegex(scale_bench.BenchError, 'status 1'):
            self.run_sim(SIM_OUTPUT + 'Error: "the battle stopped"\n', returncode=1)
        with self.assertRaisesRegex(scale_bench.BenchError, 'failed'):
            self.run_sim(SIM_OUTPUT.replace('battle fewest_mobile', 'battle fewest'))

    def test_a_figure_is_the_median_and_repeats_within_the_spread(self):
        runs = [{'mean_ms': value, 'p99_ms': value * 2} for value in (30.0, 31.0, 30.5)]
        with mock.patch('builtins.print'):
            steady = scale_bench.summarize('tick', runs, ('mean_ms', 'p99_ms'), 5.0)
            noisy = scale_bench.summarize('tick', [*runs, {'mean_ms': 36.0, 'p99_ms': 70.0}], ('mean_ms', 'p99_ms'), 5.0)
        self.assertEqual((steady['mean_ms'], steady['p99_ms'], steady['spread_percent']), (30.5, 61.0, 3.3))
        self.assertTrue(steady['repeatable'])
        self.assertEqual((noisy['spread_percent'], noisy['repeatable']), (20.0, False))

    def test_text_report_precision_reaches_spread_check(self):
        runs = [self.run_sim(SIM_OUTPUT.replace('p99_ms=55.75', f'p99_ms={value:.6f}'))[0]
                for value in (100.0, 100.0, 105.001)]
        with mock.patch('builtins.print'):
            report = scale_bench.summarize('tick', runs, ('mean_ms', 'p95_ms', 'p99_ms'), 5.0)
        self.assertFalse(report['repeatable'])
        self.assertEqual(report['unstable_metrics'], ['p99_ms'])

    def test_stable_mean_does_not_hide_a_regression_in_the_tail(self):
        runs = [{'mean_ms': 2.0, 'p95_ms': 0.0, 'p99_ms': p} for p in (100.0, 100.0, 105.001)]
        with mock.patch('builtins.print'):
            report = scale_bench.summarize('tick', runs, tuple(runs[0]), 5.0)
            self.assertFalse(report['repeatable'])
            self.assertEqual(report['unstable_metrics'], ['p99_ms'])
            self.assertEqual(report['spread_by_metric']['p95_ms'], 0.0)
            runs[1]['p95_ms'] = 0.1
            report = scale_bench.summarize('tick', runs, tuple(runs[0]), 5.0)
            self.assertIsNone(report['spread_by_metric']['p95_ms'])
            self.assertIn('p95_ms', report['unstable_metrics'])

    def test_pools_reads_every_thread_and_counts(self):
        self.assertEqual(scale_bench.pools('all,4'), (None, 4))
        self.assertEqual(scale_bench.pools('4'), (4,))
        for bad in ('', 'four', '0', 'all,-1'):
            with self.assertRaises(scale_bench.argparse.ArgumentTypeError):
                scale_bench.pools(bad)

    def test_the_launch_folder_is_one_human_against_29_computers_on_the_map(self):
        with tempfile.TemporaryDirectory() as scratch, \
                mock.patch.dict(scale_bench_client.os.environ, {'RA2_DIR': '/retail "yr"'}):
            source = Path(scratch) / 'battle.map'
            source.write_text('[Basic]\nName=Battle\n', encoding='ascii')
            folder = scale_bench_client.launch_folder(Path(scratch) / 'client', source)
            spawn = (folder / 'spawn.ini').read_text(encoding='ascii')
            self.assertEqual((folder / 'spawnmap.ini').read_text(encoding='ascii'), '[Basic]\nName=Battle\n')
            self.assertIn('ra2_dir = "/retail \\"yr\\""', (folder / 'config.toml').read_text(encoding='utf-8'))
            for name in ('VERA.INI', 'RA2MD.ini'):
                text = (folder / name).read_text(encoding='ascii')
                self.assertIn('GameResolution=1920x1080', text)
                for channel in ('Voice', 'Sound', 'Score', 'Music'):
                    self.assertIn(f'{channel}Volume=0\n', text)
        self.assertIn('PlayerCount=1\nAIPlayers=29\n', spawn)
        self.assertIn('Scenario=spawnmap.ini\n', spawn)
        for section in ('[HouseHandicaps]', '[HouseCountries]', '[HouseColors]'):
            rows = spawn.split(section + '\n')[1].split('[')[0].splitlines()
            self.assertEqual([row.split('=')[0] for row in rows], [f'Multi{n}' for n in range(2, 31)])

    def test_a_client_run_needs_its_frame_cost_up_to_the_last_frame(self):
        with tempfile.TemporaryDirectory() as scratch:
            folder = Path(scratch)

            def play(report, exit_code=0):
                def run(command, **kwargs):
                    self.assertEqual(command[1:], ['-SPAWN'])
                    self.assertEqual(
                        (kwargs['env']['VERA20K_SPAWN_HIDDEN_WINDOW'], kwargs['env']['VERA20K_SPAWN_FRAME_COST'],
                         kwargs['env']['VERA20K_SPAWN_LEAVE_AT_FRAME']), ('1', '300', '900'))
                    if report is not None:
                        (folder / 'spawn_result.json').write_text(report, encoding='utf-8')
                    return mock.Mock(returncode=exit_code)
                with mock.patch.object(scale_bench_client.subprocess, 'run', side_effect=run):
                    return scale_bench_client.client_run(Path('vera20k'), folder, (300, 900), 60.0)

            cost = play('{"result":"quit","exit_code":0,"frame_cost":{"frame_ms":12.5,"last_frame":903}}')
            self.assertEqual((cost['frame_ms'], cost['last_frame']), (12.5, 903))
            with self.assertRaisesRegex(scale_bench.BenchError, 'surface'):
                play('{"result":"quit","exit_code":0,"frame_cost":{"draw_size":[1024,768],"last_frame":900}}')
            with self.assertRaisesRegex(scale_bench.BenchError, 'surface'):
                play('{"result":"quit","exit_code":0,"frame_cost":{"draw_size":[1920,1080],"size_changes":1,"last_frame":900}}')
            winner = '{"result":"won","exit_code":10,"frame_cost":{"last_frame":900}}'
            self.assertEqual(play(winner, exit_code=10)['last_frame'], 900)
            with self.assertRaisesRegex(scale_bench.BenchError, 'exited with -6'):
                play(winner, exit_code=-6)
            with self.assertRaisesRegex(scale_bench.BenchError, 'ended early'):
                play('{"result":"quit","exit_code":0,"frame_cost":{"frame_ms":12.5,"last_frame":640}}')
            with self.assertRaisesRegex(scale_bench.BenchError, 'no frame cost'):
                play('{"result":"quit"}')
            for empty in (None, '', 'null', '[]', '{"frame_cost":null}', '{"frame_cost":[]}'):
                with self.subTest(empty=empty), self.assertRaisesRegex(scale_bench.BenchError, 'no frame cost'):
                    play(empty)
            with self.assertRaisesRegex(scale_bench.BenchError, 'ended early'):
                play('{"result":"quit","exit_code":0,"frame_cost":{"last_frame":null}}')

    def time_frames(self, *costs, spread=5.0):
        # Read the actual JSON receipts and pass the real keys through summarize.
        pending = iter(costs)

        def play(command, *, cwd, **kwargs):
            self.assertEqual(command[1:], ['-SPAWN'])
            report = {'result': 'quit', 'exit_code': 0, 'frame_cost': next(pending)}
            (cwd / 'spawn_result.json').write_text(json.dumps(report), encoding='utf-8')
            return mock.Mock(returncode=0)

        args = SimpleNamespace(no_build=True, ticks=600, runs=len(costs), wait_seconds=1, spread=spread)
        with (tempfile.TemporaryDirectory() as scratch,
              mock.patch.object(scale_bench_client, 'ROOT', Path(scratch)),
              mock.patch.object(scale_bench, 'built_binary', return_value=Path('vera20k')),
              mock.patch.object(scale_bench_client, 'launch_folder'),
              mock.patch.object(scale_bench_client.subprocess, 'run', side_effect=play),
              mock.patch.object(scale_bench, 'note_run'),
              mock.patch('builtins.print')):
            (Path(scratch) / 'target' / 'scale' / 'client').mkdir(parents=True)
            return scale_bench_client.time_client(Path('battle.map'), args, nullcontext, scale_bench.summarize)['frame']

    def test_timing_requires_evidence_of_a_fixed_surface(self):
        for key in ('draw_size', 'size_changes'):
            row = dict(FRAME_COST)
            del row[key]
            with self.assertRaisesRegex(scale_bench.BenchError, 'surface'):
                self.time_frames(row, row)

    def test_time_client_gates_every_tail_independently_of_the_mean(self):
        for series in ('draw', 'tick', 'draw_wall', 'present'):
            for percentile in ('p95', 'p99'):
                key = f'{series}_{percentile}_ms'
                with self.subTest(key=key):
                    slower = {**FRAME_COST, key: FRAME_COST[key] * 1.25}
                    report = self.time_frames(FRAME_COST, FRAME_COST, slower)
                    self.assertEqual(report[key], FRAME_COST[key])
                    self.assertEqual(report['spread_percent'], 0)
                    self.assertEqual(report['spread_by_metric'][key], 25)
                    self.assertEqual(report['unstable_metrics'], [key])
                    self.assertFalse(report['repeatable'])

    def test_time_client_compares_unrounded_tail_spread_and_accepts_zero(self):
        key = 'present_p99_ms'
        for sample, repeatable in ((41.0, True), (41.0001, False)):
            with self.subTest(sample=sample):
                report = self.time_frames(FRAME_COST, {**FRAME_COST, key: sample}, spread=2.5)
                self.assertEqual(report['spread_by_metric'][key], 2.5)
                self.assertEqual(report['repeatable'], repeatable)
        zero = dict(FRAME_COST, draw_wall_p95_ms=0.0)
        self.assertTrue(self.time_frames(zero, zero)['repeatable'])
        report = self.time_frames(zero, FRAME_COST)
        self.assertEqual(report['unstable_metrics'], ['draw_wall_p95_ms'])
        self.assertIsNone(report['spread_by_metric']['draw_wall_p95_ms'])
        json.dumps(report, allow_nan=False)

    def test_time_client_rejects_missing_and_invalid_samples(self):
        for key in ('draw_wall_p95_ms', 'draw_wall_p99_ms', 'present_p95_ms', 'present_p99_ms'):
            incomplete = FRAME_COST.copy()
            del incomplete[key]
            for cost in (incomplete, {**FRAME_COST, key: None}):
                with self.subTest(key=key, missing=key not in cost):
                    with self.assertRaisesRegex(scale_bench.BenchError, f'run 2: .*{key}'):
                        self.time_frames(FRAME_COST, cost)
        for value in (False, '40', -1.0, float('nan'), float('inf')):
            with self.subTest(value=value), self.assertRaisesRegex(scale_bench.BenchError, 'draw_p95_ms'):
                self.time_frames(dict(FRAME_COST, draw_p95_ms=value))

    def test_client_cli_reports_bench_error_as_failed_json(self):
        # Run -m in isolation. No build, game, repository or install is needed.
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            tools = root / 'tools'
            tools.mkdir()
            (tools / '__init__.py').touch()
            (tools / 'scale_map.py').touch()
            for module in (scale_bench, scale_bench_client):
                shutil.copyfile(module.__file__, tools / Path(module.__file__).name)
            (tools / 'cargo_run.py').write_text(
                'def git(*args): return ""\n'
                'def build_store(root): return root, None\n'
                'def owned_target(root, namespace): return root / "missing"\n', encoding='utf-8')
            output = root / 'bench.json'
            done = subprocess.run(
                [sys.executable, '-m', 'tools.scale_bench', 'client', '--no-build', '--json', str(output)],
                cwd=root, env={**os.environ, 'RA2_DIR': scratch, 'PYTHONPATH': scratch},
                capture_output=True, text=True, timeout=30)
            self.assertEqual(done.returncode, 1, done.stderr)
            self.assertNotIn('Traceback', done.stderr)
            failed = json.loads(output.read_text(encoding='utf-8'))['failed']
            self.assertIn('is missing', failed)
            self.assertIn(failed, done.stderr)


if __name__ == '__main__':
    unittest.main()
