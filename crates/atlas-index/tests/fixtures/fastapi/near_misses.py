import fastapi as api

app = api.FastAPI()
runtime = api.APIRouter()
computed = api.APIRouter(prefix=make_prefix())
unmounted = api.APIRouter()
other = OtherFramework()

@runtime.get("/hidden")
@computed.get("/hidden")
@unmounted.get("/hidden")
@other.get("/hidden")
@app.get(make_path(), summary="/hidden")
@app.post(f"/{name}")
def hidden():
    pass

app.include_router(runtime, prefix=make_prefix())
app.include_router(computed)
app.include_router(other, prefix="/decoy")
app.include_router(runtime, **unknown_options)

def factory(app):
    @app.get("/nested")
    def nested():
        pass

replaced = api.FastAPI()
(replaced := OtherFramework())
patched = api.FastAPI()
patched.get = other.get
app = OtherFramework()
api = OtherModule()
fake = api.FastAPI()

@app.get("/rebound")
@fake.get("/rebound")
@replaced.get("/rebound")
@patched.get("/rebound")
def rebound():
    pass
