"""The player's example must compare observations without exposing raw object IDs."""
import unittest

from tools.forge_examples.player import replay_view


class PlayerReplayViewTests(unittest.TestCase):
    def state(self, a=42, b=93):
        return dict(frame=80, after=None, groups=[[a, b], [a]], credits=30,
                    entities=[dict(id=a, cell=[3, 4], health=30),
                              dict(id=b, cell=[3, 4], health=30)],
                    view={"demo:@leader": a, "@follow": a, "demo:hero": b,
                          "demo:score": 42, "demo:@hidden": 0})

    def test_different_disclosure_order_preserves_links_and_counts(self):
        state = self.state(99, 2)
        state["entities"].reverse()
        self.assertEqual(replay_view(self.state()), replay_view(state))
        self.assertEqual(state["view"]["@follow"], 99)

    def test_equal_sprites_do_not_hide_assignment_or_value_changes(self):
        for mutate in [
            lambda x: x["groups"][0].reverse(),
            lambda x: x["groups"].append([]),
            lambda x: x["view"].update({"@follow": 93}),
            lambda x: x["view"].update({"demo:@leader": 93}),
            lambda x: x["view"].update({"demo:hero": 42}),
            lambda x: x["view"].update({"demo:score": 93}),
            lambda x: x["entities"][1].update(health=29),
            lambda x: x.update(credits=31),
        ]:
            state = self.state()
            mutate(state)
            self.assertNotEqual(replay_view(self.state()), replay_view(state))

    def test_page_duplicate_and_unknown_references_are_not_comparable(self):
        for mutate in [
            lambda x: x.update(after=123),
            lambda x: x["entities"].append(dict(x["entities"][0])),
            lambda x: x["groups"].append([11]),
            lambda x: x["view"].update({"demo:@hidden": 1234}),
        ]:
            state = self.state()
            mutate(state)
            with self.assertRaises(RuntimeError):
                replay_view(state)
