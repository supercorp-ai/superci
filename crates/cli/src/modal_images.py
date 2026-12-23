# Jobs with an image of their own (SuperCI's `snapshots`): a sandbox starts from GitHub's small image, or from the disk
# kept of a sandbox that made such an image on it; its start script, which the control plane writes, has the rest.
builds = {}
keeping = {}


async def own_sandbox(app, q, **machine):
    """A sandbox for a job with an image of its own, told which build of the image it is made on this is (it is made
    again on a newer one). One from a kept disk that Modal has no more, or cannot start, is refused: the control plane
    then asks for one from nothing."""
    at = q.get("image")
    base = job_image(at, q.get("image_secret"))
    if at not in builds:
        # (Modal builds, that is looks up, an image for an app looked up by its name alone, not for the one this is in.)
        await base.build.aio(await modal.App.lookup.aio(app.name))
        builds[at] = base.object_id
    image = modal.Image.from_id(q["from"]) if q.get("from") else base
    return await modal.Sandbox.create.aio("bash", "-c", q["start"], "superci", q["order"], app=app, image=image, workdir="/home/runner", env={"SUPERCI_BUILD": builds[at]}, **machine)


async def keep_disk(id):
    """Has a sandbox's whole disk kept for thirty days, and says its id; None while that goes on (asked again then: a
    control plane waits for an answer less long than a large disk takes)."""
    async def keep():
        sandbox = await modal.Sandbox.from_id.aio(id)
        return (await sandbox.snapshot_filesystem.aio(600)).object_id
    if id not in keeping:
        keeping[id] = asyncio.create_task(keep())
    done, _ = await asyncio.wait({keeping[id]}, timeout=15)
    return keeping.pop(id).result() if done else None
