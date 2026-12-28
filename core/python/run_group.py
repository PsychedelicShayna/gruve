"""Run the named tests of one file in the private profile prepared by run_tests.py."""
from importlib import import_module
import os
import sys
import unittest


def main():
    if os.environ.get('GRUVE_TEST') != '1':
        raise SystemExit('Run these tests with core/python/run_tests.py for a private profile')
    name = sys.argv.pop(1)
    if not sys.argv[1:] or any(t != name and not t.startswith(name + '.') for t in sys.argv[1:]):
        raise SystemExit('Expected one test module per group')
    # Discovery understands a module that skips itself at import. Named
    # loading does not. Import once, before constructing any test cases.
    try:
        import_module(name)
    except unittest.SkipTest as exc:
        @unittest.skip(str(exc))
        def optional():
            pass

        print(f'Skipped {name}: {exc}', file=sys.stderr)
        result = unittest.TextTestRunner().run(unittest.FunctionTestCase(optional, description=name))
        return not result.wasSuccessful()
    unittest.main(module=None)


if __name__ == '__main__':
    raise SystemExit(main())
