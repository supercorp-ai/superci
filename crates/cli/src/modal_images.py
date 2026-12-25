# Jobs with an image of their own (SuperCI's `snapshots`): a sandbox starts from GitHub's small image, or from the disk
# kept of a sandbox that made such an image on it; its start script, which the control plane writes, has the rest.
builds = {}
fetching = {}
keeping = {}


async def fetched(app, at, image, waits=None):
    """Whether Modal has an image, which it fetches the first time it is asked for. A large one takes it minutes, longer
    than a control plane waits for an answer: one that asks again (`waits`: how long it waits now, in seconds) is told
    that it is still being fetched."""
    if at in builds:
        return True

    async def fetch():
        # (Modal builds, that is looks up, an image for an app looked up by its name alone, not for the one this is in.)
        await image.build.aio(await modal.App.lookup.aio(app.name))
        return image.object_id
    if at not in fetching:
        fetching[at] = asyncio.create_task(fetch())
    task = fetching[at]
    done, _ = await asyncio.wait({task}, timeout=waits)
    if not done:
        return False
    fetching.pop(at, None)
    builds[at] = task.result()
    return True


async def own_sandbox(app, q, **machine):
    """A sandbox for a job with an image of its own, told which build of the image it is made on this is (it is made
    again on a newer one). One from a kept disk that Modal has no more, or cannot start, is refused: the control plane
    then asks for one from nothing. None while Modal fetches the image (see `fetched`)."""
    at = q.get("image")
    base = job_image(at, q.get("image_secret"))
    if not await fetched(app, at, base, q.get("waits")):
        return None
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
