# Shared by the launcher, control plane and Functions. The shell runs inside
# the job container so the CPU in the log is the one visible to the job.
# The job runs as root, and GitHub's runner image lets only the sudo group use sudo (no rule for root, no
# sudoers.d): `sudo apt-get …` failed. Root is let in, only where sudo refuses it.
SUDO = "\nif [ \"$(id -u)\" = 0 ] && command -v sudo >/dev/null && ! sudo -n true 2>/dev/null; then echo 'root ALL=(ALL:ALL) NOPASSWD:ALL' >> /etc/sudoers; fi\n"


def runner_command(jit, fail=None, check=None, sandbox=None):
    machine = "Modal Functions"
    if sandbox is not None:
        machine = f"Modal, {int(sandbox.get('cpu') or 2)} CPU, {int(sandbox.get('ram_gb') or 8)} GB"
    setup = "root=/home/runner\nmachine='" + machine + "'\ndocker='none in Modal'\n" + r"""__SETUP_INFO__""" + SUDO
    hook = ""
    if fail:
        hook = "printf '#!/bin/bash\\necho %s | base64 -d\\nexit 1\\n' \"$2\" > /tmp/superci-fail.sh"
        name = "fail"
    elif check:
        hook = 'echo "$2" | base64 -d > /tmp/superci-check.sh'
        name = "check"
    if hook:
        hook += f" && chmod 755 /tmp/superci-{name}.sh && export ACTIONS_RUNNER_HOOK_JOB_STARTED=/tmp/superci-{name}.sh || exit 1\n"
    return ["bash", "-c", setup + hook + 'export LANG="${LANG:-C.UTF-8}"\nexec /home/runner/run.sh --jitconfig "$1"', "superci", jit, fail or check or ""]
