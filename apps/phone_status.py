"""What the recent receiver reports say about the phone microphone."""
import json
import re
import subprocess
import time

RECEIVERS = ('voiceportald.service', *(f'voiceportald-src{i}.service' for i in range(1, 5)))
SENDING = 'sending audio to this PC'
MIXED = 'sending audio to this PC, many packets rejected. Check for a second sender'
IDLE = 'sending audio, no app listening'
BUSY = 'sending audio, receiver busy'
REJECTED = 'packets rejected'
QUIET = 'no recent audio'


def phone(line, age):
    """The receiver reports every 30 seconds. Only a successful FIFO write increments frames."""
    counts = dict(re.findall(r'\b(frames|no_consumer_frames|dropped|rejected)=(\d{1,20})\b', line))
    if 'frames' not in counts or age < 0:
        return None
    if age > 45:
        return QUIET
    if int(counts['frames']):
        if int(counts.get('rejected', 0)) > 100:
            return MIXED
        return SENDING
    if int(counts.get('no_consumer_frames', 0)):
        return IDLE
    if int(counts.get('dropped', 0)):
        return BUSY
    if int(counts.get('rejected', 0)):
        return REJECTED
    return QUIET


def phone_reports(lines, now):
    """Take the newest actual report per receiver, regardless of journal ordering."""
    latest = {}
    for line in lines:
        try:
            entry = json.loads(line)
            unit = entry['_SYSTEMD_USER_UNIT']
            at = int(entry['__REALTIME_TIMESTAMP']) / 1e6
            report = phone(entry['MESSAGE'], now - at)
        except (ValueError, KeyError, TypeError, OverflowError):
            continue
        if unit in RECEIVERS and report and (unit not in latest or at > latest[unit][0]):
            latest[unit] = at, report
    states = {report for _, report in latest.values()}
    return next((state for state in (MIXED, SENDING, IDLE, BUSY, REJECTED) if state in states), QUIET)


def status():
    units = [part for unit in RECEIVERS for part in ('-u', unit)]
    try:
        result = subprocess.run(['journalctl', '--user', '--boot', *units, '--since=-75s', '-n', '80',
                                 '-o', 'json', '--output-fields=MESSAGE,_SYSTEMD_USER_UNIT', '--no-pager'],
                                capture_output=True, text=True, timeout=2, check=True)
        return phone_reports(result.stdout.splitlines(), time.time())
    except (OSError, subprocess.SubprocessError, UnicodeError):
        return 'unknown'
