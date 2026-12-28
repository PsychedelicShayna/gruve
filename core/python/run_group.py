"""Run one group of named tests in the private environment prepared by run_tests.py."""
import unittest


class NamedTests(unittest.TestLoader):
    def loadTestsFromName(self, name, module=None):
        # Discovery handles a module that skips itself at import. The named
        # loader lets the same exception escape before any other tests run.
        try:
            return super().loadTestsFromName(name, module)
        except unittest.SkipTest as exc:
            reason = str(exc)

            def skipped():
                raise unittest.SkipTest(reason)

            return self.suiteClass([unittest.FunctionTestCase(skipped, description=name)])


if __name__ == '__main__':
    unittest.main(module=None, testLoader=NamedTests())
