"""Unit tests for strict CSV and nvidia-smi process output parsing."""

import unittest

from gpu_monitor.parser import (
    GpuDataError,
    parse_csv,
    parse_gpu_snapshot,
    parse_remote_output,
    project_path,
)


def make_row(
    index: int,
    uuid: str | None = None,
    name: str = "NVIDIA A800",
    util: str = "79",
    temp: str = "42",
    power: str = "64",
) -> str:
    return f'{index}, {uuid or f"GPU-{index}"}, "{name}", 800, 80000, 81920, {util}, {temp}, {power}'


class ParserTests(unittest.TestCase):
    def test_single_and_multi_gpu_counts(self) -> None:
        self.assertEqual(len(parse_gpu_snapshot(make_row(0))), 1)
        self.assertEqual(len(parse_gpu_snapshot("\n".join(make_row(i) for i in range(8)))), 8)
        self.assertEqual(len(parse_gpu_snapshot("\n".join(make_row(i) for i in range(13)))), 13)

    def test_sorting_and_csv_edge_cases(self) -> None:
        gpus = parse_gpu_snapshot(f"{make_row(3)}\n{make_row(1)}")
        self.assertEqual([g.index for g in gpus], [1, 3])
        self.assertEqual(parse_gpu_snapshot(make_row(0, uuid="changed"))[0].uuid, "changed")
        self.assertEqual(parse_gpu_snapshot(make_row(0, name="A800, SXM"))[0].name, "A800, SXM")
        self.assertEqual(parse_csv('"a""b",x')[0][0], 'a"b')
        self.assertEqual(len(parse_csv("a,b\r\nc,d")), 2)

    def test_unknown_sensor_values(self) -> None:
        gpu = parse_gpu_snapshot(make_row(0, util="N/A", temp="[N/A]", power="Not Supported"))[0]
        self.assertIsNone(gpu.utilization_percent)
        self.assertIsNone(gpu.temperature_c)
        self.assertIsNone(gpu.power_w)

    def test_invalid_snapshots_rejected(self) -> None:
        invalid_cases = [
            "",
            f"{make_row(0)}\n{make_row(0)}",
            f"{make_row(0)}\n{make_row(0, uuid='GPU-other')}",
            f"{make_row(0)}\n{make_row(1, uuid='GPU-0')}",
            "0, id, name",
            make_row(0).replace("800, 80000", "-1, 80000"),
            make_row(0).replace("800, 80000", "90000, 80000"),
            make_row(0).replace("81920", "0"),
            make_row(0, util="101"),
            make_row(0, power="-1"),
            make_row(0).replace("800, 80000", "Infinity, 80000"),
            '"unfinished',
        ]
        for csv_text in invalid_cases:
            with self.subTest(csv=csv_text):
                with self.assertRaises(GpuDataError):
                    parse_gpu_snapshot(csv_text)

    def test_processes_and_project_path(self) -> None:
        output = (
            f"{make_row(0)}\n{make_row(1)}\n##processes\n"
            "GPU-0\t42\t2048\talice\t 01:02:03\t/home/alice/llm-ft\tpython train.py --lr 1e-4\n"
            "GPU-0\t43\t[N/A]\tbob\t05:00\t\t/usr/bin/python3 /home/bob/proj/run.py\n"
            "garbage line\n"
        )
        gpus = parse_remote_output(output)
        self.assertEqual(len(gpus[0].processes), 2)
        self.assertEqual(len(gpus[1].processes), 0)

        alice, bob = gpus[0].processes
        self.assertEqual(alice.user, "alice")
        self.assertEqual(alice.used_mib, 2048.0)
        self.assertEqual(alice.elapsed, "01:02:03")
        self.assertIsNone(bob.used_mib)
        self.assertIsNone(bob.cwd)
        self.assertEqual(project_path(alice), "~/llm-ft")
        self.assertEqual(project_path(bob), "~/proj/run.py")
        self.assertEqual(len(parse_remote_output(make_row(0))[0].processes), 0)


if __name__ == "__main__":
    unittest.main()
