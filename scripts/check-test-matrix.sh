#!/bin/sh
# short way to run the check in scripts/test_matrix.py
exec python3 "$(dirname "$0")/test_matrix.py" check
